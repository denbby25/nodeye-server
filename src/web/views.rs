use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App, alerts, auth::Problem, charts, enrollment, monitor, operations::exact_docker_id, settings,
};

#[derive(Deserialize)]
#[serde(tag = "page", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum View {
    Overview,
    Servers {
        agent: Option<Uuid>,
        interface: Option<String>,
        probe: Option<Uuid>,
        list: Option<ServerList>,
        #[serde(default)]
        charts: bool,
    },
    Docker {
        agent: Option<Uuid>,
    },
    Containers {
        agent: Option<Uuid>,
        container: Option<String>,
    },
    ContainerLogs {
        agent: Option<Uuid>,
        container: String,
    },
    Uptime {
        probe: Option<Uuid>,
    },
    Alerts {
        agent: Option<Uuid>,
        #[serde(default)]
        list: alerts::Filters,
    },
    Account,
    Settings,
}

const SERVER_PAGE_SIZE: usize = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ServerList {
    search: Option<String>,
    status: Option<ServerStatus>,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ServerStatus {
    Online,
    Offline,
    Paused,
    Pending,
}

#[derive(Deserialize, Serialize)]
struct ServerCursor(i64, String, Uuid);

pub(super) async fn snapshot(app: &App, view: &View) -> Result<Value, Problem> {
    let time_zone = settings::time_zone(&app.db).await?;
    let display_zone = time_zone.parse().unwrap_or(Tz::UTC);
    let mut data = match view {
        View::Overview => overview(app, display_zone).await,
        View::Servers {
            agent,
            interface,
            probe,
            charts,
            list,
        } => match (agent, list) {
            (Some(agent), None) => {
                server_detail(app, *agent, interface.as_deref(), *probe, *charts).await
            }
            (None, Some(list)) => server_page(app, list).await,
            (None, None) => Ok(json!({"servers":server_rows(app, true, None).await?})),
            (Some(_), Some(_)) => Err(Problem::INVALID),
        },
        View::Docker { agent } => docker(app, *agent).await,
        View::Containers { agent, container } => {
            containers(app, *agent, container.as_deref()).await
        }
        View::ContainerLogs { agent, container } => {
            if !exact_docker_id(container) {
                return Err(Problem::INVALID);
            }
            Ok(json!({
                "containers":container_list(app, *agent, Some(container)).await?,
            }))
        }
        View::Uptime { probe } => uptime(app, *probe, display_zone).await,
        View::Alerts { agent, list } => {
            let mut page = alerts::list(&app.db, *agent, list, display_zone).await?;
            page["server_options"] = json!(server_options(app, None).await?);
            Ok(page)
        }
        View::Account => Ok(json!({})),
        View::Settings => {
            let (settings, origin): (Value, String) = sqlx::query_as(
                "SELECT json_object('id',id,'name',name),
                    COALESCE(server_url, ?1) FROM local_instance",
            )
            .bind(&app.config.default_server_url)
            .fetch_one(&app.db)
            .await?;
            let general = settings::general(&app.db).await?;
            Ok(json!({"installation":settings,"origin":origin,"general":general}))
        }
    }?;
    if let Value::Object(body) = &mut data {
        body.insert("time_zone".into(), json!(time_zone));
        let (unread, latest) = alerts::status(&app.db).await?;
        body.insert("unread_alerts".into(), json!(unread));
        body.insert("latest_alert_id".into(), json!(latest));
        body.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
    }
    Ok(data)
}

async fn overview(app: &App, zone: Tz) -> Result<Value, Problem> {
    let online = app.gateway.online().into_iter().collect::<Vec<_>>();
    let mut counts: Value = sqlx::query_scalar(
        "SELECT json_object(
            'servers',(SELECT count(*) FROM agent WHERE ready),
            'online',(SELECT count(*) FROM agent WHERE ready AND id IN (SELECT value FROM json_each(?1))
                AND enabled AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds')),
            'uptime',checks.up,
            'checks',checks.total,
            'checks_down',checks.down,
            'checks_pending',checks.pending,
            'checks_paused',checks.paused,
            'alerts',(SELECT count(*) FROM alert_event
                WHERE created_at>=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-1 day'))
        ) FROM (
            SELECT count(*) AS total,
                count(*) FILTER (WHERE enabled AND connected AND status='up') AS up,
                count(*) FILTER (WHERE enabled AND connected AND status='down') AS down,
                count(*) FILTER (WHERE enabled AND (NOT connected OR status NOT IN ('up','down'))) AS pending,
                count(*) FILTER (WHERE NOT enabled) AS paused
            FROM (SELECT *, coalesce(agent_id IN (SELECT value FROM json_each(?2)),false) AS connected FROM uptime_probe)
        ) checks"
    ).bind(json!(online)).bind(json!(app.gateway.uptime_agents())).fetch_one(&app.db).await?;
    let servers = server_rows(app, false, None).await?;
    counts["containers"] = json!(
        servers
            .iter()
            .filter_map(|server| server["containers"].as_u64())
            .sum::<u64>()
    );
    Ok(
        json!({"counts":counts,"servers":servers,"alerts":alerts::recent(&app.db, zone).await?,"observed_at":Utc::now()}),
    )
}

async fn server_page(app: &App, page: &ServerList) -> Result<Value, Problem> {
    let after = page
        .after
        .as_deref()
        .map(|value| {
            if value.len() > 256 {
                return Err(Problem::INVALID);
            }
            let decoded = URL_SAFE_NO_PAD
                .decode(value)
                .map_err(|_| Problem::INVALID)?;
            serde_json::from_slice::<ServerCursor>(&decoded).map_err(|_| Problem::INVALID)
        })
        .transpose()?;
    let search = page
        .search
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let host_matches = (!search.is_empty()).then(|| app.gateway.hosts_matching(&search));
    let online = matches!(
        page.status,
        Some(ServerStatus::Online | ServerStatus::Offline)
    )
    .then(|| app.gateway.online());
    let status = page.status.as_ref().map(|value| match value {
        ServerStatus::Online => "online",
        ServerStatus::Offline => "offline",
        ServerStatus::Paused => "paused",
        ServerStatus::Pending => "pending",
    });
    let mut keys: Vec<(i64, String, Hyphenated)> = sqlx::query_as(
        "SELECT -priority,enrolled_at,id FROM agent
         WHERE ready AND (?1 IS NULL OR (-priority,enrolled_at,id)>(?1,?2,?3))
           AND (?4='' OR instr(lower(name),?4)>0
                OR id IN (SELECT value FROM json_each(?5)))
           AND (?6 IS NULL OR ?6=CASE
                WHEN NOT enabled THEN 'paused'
                WHEN last_seen_at IS NULL THEN 'pending'
                WHEN last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds')
                    AND id IN (SELECT value FROM json_each(?7)) THEN 'online'
                ELSE 'offline' END)
         ORDER BY -priority,enrolled_at,id LIMIT ?8",
    )
    .bind(after.as_ref().map(|cursor| cursor.0))
    .bind(after.as_ref().map(|cursor| &cursor.1))
    .bind(after.as_ref().map(|cursor| cursor.2.hyphenated()))
    .bind(search)
    .bind(json!(host_matches))
    .bind(status)
    .bind(json!(online))
    .bind((SERVER_PAGE_SIZE + 1) as i64)
    .fetch_all(&app.db)
    .await?;
    let has_next = keys.len() > SERVER_PAGE_SIZE;
    keys.truncate(SERVER_PAGE_SIZE);
    let next = keys
        .last()
        .filter(|_| has_next)
        .map(|(priority, enrolled, id)| {
            let cursor = ServerCursor(*priority, enrolled.clone(), id.into_uuid());
            URL_SAFE_NO_PAD.encode(json!(cursor).to_string())
        });
    let ids: Vec<_> = keys.into_iter().map(|(_, _, id)| id.into_uuid()).collect();
    Ok(json!({"servers":server_rows(app, true, Some(&ids)).await?, "next_cursor":next}))
}

async fn server_rows(
    app: &App,
    include_storage: bool,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Value>, sqlx::Error> {
    if ids.is_some_and(<[Uuid]>::is_empty) {
        return Ok(Vec::new());
    }
    let (online, hosts) = app.gateway.hosts(ids);
    let mut servers: Vec<Value> = sqlx::query_scalar("WITH agents AS (
        SELECT agent.id,name,priority,enabled,enrolled_at,last_seen_at,agent_version,host.value AS metrics,
            agent.id IN (SELECT value FROM json_each(?1)) AND enabled
            AND coalesce(last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds'),false) AS online
        FROM agent LEFT JOIN json_each(?3) host ON host.key=agent.id
        WHERE ready AND agent.id IN (
            SELECT value FROM json_each(?4)
            UNION ALL SELECT id FROM agent WHERE ?4 IS NULL AND ready
        )
    ), details AS (
        SELECT agents.*, json_object(
            'id',id,'name',name,'priority',priority,'last_seen_at',last_seen_at,
            'enabled',json(iif(enabled,'true','false')),'online',json(iif(online,'true','false')),
            'agent_version',agent_version,'cpu',metrics->'$.cpu','memory',metrics->'$.memory',
            'uptime_seconds',CASE WHEN online THEN metrics->'$.uptime_seconds' END,
            'network_rates',json(CASE WHEN online AND json_type(metrics,'$.network')='array' THEN (
                SELECT json_object('receive_rate',sum(link.value->>'receive_rate'),
                    'transmit_rate',sum(link.value->>'transmit_rate'))
                FROM json_each(metrics, '$.network') link
                WHERE link.value->>'name' NOT GLOB 'lo*'
                    AND link.value->>'name' NOT GLOB 'docker*'
                    AND link.value->>'name' NOT GLOB 'br-*'
                    AND link.value->>'name' NOT GLOB 'veth*'
                    AND link.value->>'name' NOT GLOB 'bond*'
                    AND link.value->>'name' NOT GLOB 'cali*'
                    AND link.value->>'received' > 0 AND link.value->>'transmitted' > 0
            ) END)) AS summary
        FROM agents
    ) SELECT CASE WHEN ?2 THEN
            json_set(summary,
                '$.ip_address',metrics->>'$.addresses[0].address',
                '$.load',CASE WHEN online THEN metrics->'$.load' END,
                '$.storage',json((
                    SELECT CASE WHEN count(*)=0 THEN NULL ELSE json_object(
                        'path',CASE WHEN count(*)=1 THEN min(disk.value->>'path') END,
                        'disks',count(*),
                        'used',sum(disk.value->>'used'),
                        'capacity',sum(disk.value->>'capacity'),
                        'available',sum(disk.value->>'available')
                    ) END
                    FROM json_each(metrics, '$.filesystems') disk WHERE disk.type='object'
                ))
            )
        ELSE summary END
        FROM details ORDER BY -priority,enrolled_at,id")
        .bind(json!(online)).bind(include_storage).bind(hosts).bind(ids.map(|ids| json!(ids)))
        .fetch_all(&app.db).await?;
    for server in &mut servers {
        let inventory = server["id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .and_then(|id| app.gateway.inventory(id));
        server["host"] = inventory
            .as_ref()
            .map_or(Value::Null, |value| value.data["docker_host"].clone());
        server["containers"] = json!(
            inventory
                .as_ref()
                .and_then(|value| value.data["containers"].as_array())
                .map_or(0, Vec::len)
        );
    }
    Ok(servers)
}

async fn server_detail(
    app: &App,
    agent: Uuid,
    interface: Option<&str>,
    probe: Option<Uuid>,
    charts: bool,
) -> Result<Value, Problem> {
    let servers = server_rows(app, true, Some(&[agent])).await?;
    let Some(server) = servers.first() else {
        return Ok(json!({"servers":servers}));
    };
    let logical_cpus = server["host"]["cpus"]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok());
    let latest = app.gateway.latest(agent);
    let detail = latest
        .as_ref()
        .map(|sample| json!({"metrics":sample["host"],"observed_at":sample["observed_at"]}));
    let history: Vec<Value> = if charts {
        Vec::new()
    } else {
        let name = latest.as_ref().and_then(|sample| {
            let links = sample["host"]["network"].as_array()?;
            interface
                .and_then(|name| links.iter().find(|link| link["name"] == name))
                .or_else(|| links.first())?["name"]
                .as_str()
        });
        app.gateway.samples(agent).iter().rev().map(|sample| {
            let host = &sample["host"];
            let network = name.and_then(|name| host["network"].as_array()?.iter().find(|link| link["name"] == name));
            json!({"time":sample["observed_at"],"cpu":host["cpu"],"memory":host["memory"],"network":network.map(|link| [link])})
        }).collect()
    };
    let chart = if charts {
        latest
            .as_ref()
            .map(|sample| charts::frame(sample, logical_cpus))
    } else {
        None
    };
    let probes: Vec<(Hyphenated, Value)> = sqlx::query_as(
        "SELECT id,json_object('id',id,'name',name,
            'target',CASE WHEN settings->>'kind'='push' THEN '' ELSE target END,
            'enabled',json(iif(enabled,'true','false')),
            'status',CASE WHEN ?2 THEN status ELSE 'offline' END,'latency_ms',latency_ms)
         FROM uptime_probe WHERE agent_id=?1 ORDER BY enabled DESC,name,id",
    )
    .bind(agent.hyphenated())
    .bind(app.gateway.uptime_agents().contains(&agent))
    .fetch_all(&app.db)
    .await?;
    let selected_probe = probes
        .iter()
        .find(|(id, _)| Some(id.into_uuid()) == probe)
        .or_else(|| probes.first());
    let latency = match selected_probe {
        Some((id, _)) => Some(
            json!({"probe":id.into_uuid(),"history":probe_history(app, id.into_uuid()).await?}),
        ),
        None => None,
    };
    let mut data = docker_detail(app, agent).await?;
    data["servers"] = json!(servers);
    data["detail"] = json!(detail);
    data["history"] = json!(history);
    data["origin"] = json!(enrollment::server_url(&app.db, &app.config.default_server_url).await?);
    data["chart"] = json!(chart);
    data["grpc_traffic"] = json!(app.gateway.grpc_traffic(agent));
    data["server_probes"] = json!(
        probes
            .into_iter()
            .map(|(_, probe)| probe)
            .collect::<Vec<_>>()
    );
    data["latency"] = json!(latency);
    Ok(data)
}

async fn docker(app: &App, requested: Option<Uuid>) -> Result<Value, Problem> {
    let favorite = settings::docker_favorite(&app.db).await?;
    let options = server_options(app, None).await?;
    let option_id = |option: &Value| {
        option["id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
    };
    let agent = requested
        .into_iter()
        .chain(favorite)
        .find(|id| options.iter().any(|option| option_id(option) == Some(*id)))
        .or_else(|| options.first().and_then(option_id));
    let mut data = json!({});
    if let Some(agent) = agent {
        let servers = server_rows(app, false, Some(&[agent])).await?;
        if let Some(server) = servers.first() {
            let logical_cpus = server["host"]["cpus"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok());
            let sample = app.gateway.latest(agent);
            data = docker_detail(app, agent).await?;
            data["chart"] = json!(
                sample
                    .as_ref()
                    .map(|sample| charts::frame(sample, logical_cpus))
            );
            data["detail"] = json!(sample.as_ref().map(|sample| json!({
                "observed_at":sample["observed_at"], "metrics":null,
            })));
            data["servers"] = json!(servers);
        }
    }
    data["server_options"] = json!(options);
    data["docker_agent"] = json!(agent);
    data["favorite_docker_agent"] = json!(favorite);
    Ok(data)
}

async fn docker_detail(app: &App, agent: Uuid) -> Result<Value, Problem> {
    let mut containers = container_list(app, Some(agent), None).await?;
    let limited = containers.len() > 500;
    containers.truncate(500);
    let inventory = app.gateway.inventory(agent);
    Ok(json!({
        "containers":containers,"limited":limited,"controls":app.gateway.controls(agent),
        "recreate":app.gateway.recreate(agent),"remove":app.gateway.remove_containers(agent),
        "prune":app.gateway.can_prune(agent),
        "auto_updates":settings::auto_updates(&app.db, agent).await?,
        "docker_summary":docker_summary(app, agent, inventory.as_deref()).await?,
        "docker_inventory_revision":inventory.map(|value| value.resource_revision),
    }))
}

async fn docker_summary(
    app: &App,
    agent: Uuid,
    inventory: Option<&crate::gateway::LiveInventory>,
) -> Result<Value, sqlx::Error> {
    let containers = inventory.map(|inventory| &inventory.data["containers"]);
    let (updates, updates_checked_at): (Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT CASE WHEN ?2 IS NOT NULL THEN (
            SELECT count(*) FROM json_each(?2) c
            JOIN image_update u ON u.agent_id=?1 AND u.docker_id=c.value->>'id'
                AND u.reference=c.value->>'image' AND u.checked_at>=unixepoch()-900
        ) END, strftime('%Y-%m-%dT%H:%M:%SZ',a.last_image_check_at,'unixepoch')
        FROM agent a WHERE a.id=?1",
    )
    .bind(agent.hyphenated())
    .bind(containers.map(sqlx::types::Json))
    .fetch_optional(&app.db)
    .await?
    .unwrap_or_default();
    if inventory.is_none() && updates_checked_at.is_none() {
        return Ok(Value::Null);
    }
    let items = containers.and_then(Value::as_array);
    Ok(json!({
        "images":inventory.map(|inventory| &inventory.data["resources"]["images_usage"]),
        "volumes":inventory.map(|inventory| &inventory.data["resources"]["volumes_usage"]),
        "running":items.map(|items| items.iter().filter(|item| item["state"] == "running").count()),
        "unhealthy":items.map(|items| items.iter().filter(|item| item["health"] == "unhealthy").count()),
        "total":items.map(Vec::len),
        "updates":updates,
        "updates_checked_at":updates_checked_at,
    }))
}

async fn container_list(
    app: &App,
    agent: Option<Uuid>,
    container: Option<&str>,
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT json_set(c.value,'$.agent',a.id,'$.server_name',a.name,
            '$.image_update',json(iif(u.docker_id IS NOT NULL,'true','false')),
            '$.fresh',json(iif(a.enabled
                AND a.last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds'),'true','false')))
        FROM agent a JOIN json_each(?1) live ON live.key=a.id CROSS JOIN json_each(live.value) c
        LEFT JOIN image_update u ON u.agent_id=a.id AND u.docker_id=c.value->>'id'
            AND u.reference=c.value->>'image' AND u.checked_at>=unixepoch()-900
        WHERE a.ready AND a.id IN (
            SELECT ?2 WHERE ?2 IS NOT NULL
            UNION ALL SELECT id FROM agent WHERE ?2 IS NULL AND ready
        ) AND (?3 IS NULL OR c.value->>'id'=?3)
        ORDER BY a.name,c.value->>'name',a.id,c.value->>'id' LIMIT 501",
    )
    .bind(app.gateway.container_lists(agent))
    .bind(agent.map(|id| id.hyphenated()))
    .bind(container)
    .fetch_all(&app.db)
    .await
}

async fn containers(
    app: &App,
    agent: Option<Uuid>,
    container: Option<&str>,
) -> Result<Value, Problem> {
    let mut list = container_list(app, None, None).await?;
    let limited = list.len() > 500;
    list.truncate(500);
    let Some((agent, container)) = agent.zip(container) else {
        return Ok(json!({"containers":list,"limited":limited}));
    };
    if !exact_docker_id(container) {
        return Err(Problem::INVALID);
    }
    let selected = if limited {
        container_list(app, Some(agent), Some(container))
            .await?
            .pop()
    } else {
        None
    };
    let samples = app.gateway.samples(agent);
    let lookup = |sample: &Value| {
        sample["containers"]
            .as_array()
            .and_then(|containers| containers.iter().find(|item| item["id"] == container))
            .cloned()
    };
    let metrics = samples.last().and_then(|sample| {
        let mut item = lookup(sample)?;
        item["observed_at"] = sample["observed_at"].clone();
        Some(item)
    });
    let history: Vec<_> = samples
        .iter()
        .rev()
        .filter_map(|sample| {
            let item = lookup(sample)?;
            Some(json!({"time":sample["observed_at"],"cpu":item["cpu"],"memory":item["memory"]}))
        })
        .collect();
    let operations: Vec<Value> = sqlx::query_scalar(
        "SELECT json_object('id',id,'agent_id',agent_id,'docker_id',docker_id,'action',action,'state',state,
            'message',message,'created_at',created_at,'deadline_at',deadline_at)
        FROM container_operation WHERE agent_id=?1 AND docker_id=?2 ORDER BY created_at DESC LIMIT 20"
    ).bind(agent.hyphenated()).bind(container).fetch_all(&app.db).await?;
    Ok(
        json!({"containers":list,"limited":limited,"selected_container":selected,"metrics":metrics,
        "history":history,"operations":operations,"controls":app.gateway.controls(agent)}),
    )
}

async fn uptime(app: &App, probe: Option<Uuid>, display_zone: Tz) -> Result<Value, Problem> {
    let online = monitor::online_agents(&app.db, &app.gateway.uptime_agents()).await?;
    let selected = probe.map(|id| id.hyphenated());
    let mut probes: Vec<Value> = sqlx::query_scalar(
        "SELECT json_object('id',p.id,'name',p.name,
        'target',CASE WHEN p.settings->>'kind'='push' THEN '' ELSE p.target END,
        'kind',coalesce(p.settings->>'kind',iif(p.target LIKE 'tcp:%','tcp','http')),
        'settings',json(CASE WHEN p.id=?1 THEN p.settings END),
        'interval_seconds',p.interval_seconds,'enabled',json(iif(p.enabled,'true','false')),
        'status',CASE WHEN p.maintenance THEN 'maintenance'
                      WHEN p.agent_id IS NULL THEN 'unassigned'
                      WHEN p.agent_id NOT IN (SELECT value FROM json_each(?2)) THEN 'offline'
                      ELSE p.status END,
        'latency_ms',p.latency_ms,'last_checked_at',p.last_checked_at,'message',p.last_message,
        'certificate_days',p.certificate_days,'agent_id',p.agent_id,'agent_name',a.name,
        'maintenance',json(iif(p.maintenance,'true','false')),
        'heartbeats',json((SELECT json_group_array(CASE WHEN pending THEN 'pending'
            WHEN success THEN 'up' ELSE 'down' END) FROM (
            SELECT pending,success FROM metrics.probe_result WHERE probe_id=p.id
            ORDER BY observed_at DESC LIMIT 24))),
        'availability',(SELECT avg(success)*100 FROM metrics.probe_result WHERE probe_id=p.id AND NOT pending
            AND observed_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-24 hours')))
        FROM uptime_probe p LEFT JOIN agent a ON a.id=p.agent_id ORDER BY p.name,p.id",
    )
    .bind(selected)
    .bind(json!(online))
    .fetch_all(&app.db)
    .await?;
    for probe in &mut probes {
        probe["last_checked_timestamp"] =
            display_timestamp(&probe["last_checked_at"], display_zone);
    }
    let mut push_url = None;
    let mut history = if let Some(id) = probe {
        if let Some((agent, token)) = sqlx::query_as::<_, (Hyphenated, String)>(
            "SELECT agent_id,target FROM uptime_probe WHERE id=?1 AND agent_id IS NOT NULL AND settings->>'kind'='push'",
        )
        .bind(id.hyphenated()).fetch_optional(&app.db).await?
            && let Some(base) = app.gateway.uptime_push_url(agent.into_uuid())
        {
            push_url = Some(format!("{}/uptime/push/{token}", base.trim_end_matches('/')));
        }
        probe_history(app, id).await?
    } else {
        Vec::new()
    };
    for sample in &mut history {
        sample["timestamp"] = display_timestamp(&sample["observed_at"], display_zone);
    }
    let events = crate::uptime_history::events(&app.db, probe, display_zone).await?;
    let summary = if let Some(probe) = probe {
        crate::uptime_history::summary(&app.db, probe).await?
    } else {
        Value::Null
    };
    Ok(
        json!({"probes":probes,"history":history,"push_url":push_url,"uptime_events":events,"uptime_summary":summary,
            "server_options":server_options(app, Some(&online)).await?}),
    )
}

fn display_timestamp(value: &Value, zone: Tz) -> Value {
    json!(
        value
            .as_str()
            .and_then(|value| value.parse::<DateTime<Utc>>().ok())
            .map(|instant| crate::time_zone::display(instant, zone))
    )
}

pub(super) async fn server_options(
    app: &App,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT json_object('id',id,'name',name) FROM agent WHERE ready
            AND (?1 IS NULL OR id IN (SELECT value FROM json_each(?1)))
         ORDER BY name COLLATE BINARY,id",
    )
    .bind(ids.map(|ids| json!(ids)))
    .fetch_all(&app.db)
    .await
}

async fn probe_history(app: &App, probe: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT json_object('observed_at',observed_at,'success',json(iif(success,'true','false')),'latency_ms',latency_ms,'message',message,'pending',json(iif(pending,'true','false')))
         FROM metrics.probe_result
         WHERE probe_id=?1 ORDER BY observed_at DESC LIMIT 60",
    )
    .bind(probe.hyphenated())
    .fetch_all(&app.db)
    .await
}
