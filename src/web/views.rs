use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json;
use tokio::{sync::Mutex as AsyncMutex, time::Instant};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App, alerts,
    auth::Problem,
    charts, enrollment,
    gateway::LiveInventory,
    image_updates::RESULT_TTL_SECONDS,
    monitor,
    operations::exact_docker_id,
    settings,
    uptime_heartbeat::{self, DETAIL_HEARTBEAT_SLOTS, HeartbeatCheck, LIST_HEARTBEAT_SLOTS},
};

#[derive(Deserialize, PartialEq)]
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

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct ServerList {
    search: Option<String>,
    status: Option<ServerStatus>,
    after: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum ServerStatus {
    Online,
    Offline,
    Paused,
    Pending,
}

#[derive(Deserialize, Serialize)]
struct ServerCursor(i32, i64, String, Uuid);

const SNAPSHOT_REUSE: Duration = Duration::from_millis(900);
const MAX_CACHED_SNAPSHOT_BYTES: usize = 512 * 1024;

/// Each workspace shares refreshes for identical views among its active sockets.
#[derive(Default)]
pub(crate) struct LiveSnapshots {
    views: Mutex<Vec<Weak<LiveView>>>,
}

impl LiveSnapshots {
    pub(super) fn subscribe(&self, view: View) -> Arc<LiveView> {
        let mut views = self.views.lock().expect("live snapshot registry");
        views.retain(|entry| entry.strong_count() != 0);
        if let Some(shared) = views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|entry| entry.view == view)
        {
            return shared;
        }
        let shared = Arc::new(LiveView {
            view,
            last: AsyncMutex::new(None),
        });
        views.push(Arc::downgrade(&shared));
        shared
    }
}

pub(super) struct LiveView {
    pub(super) view: View,
    last: AsyncMutex<Option<(Instant, Arc<str>)>>,
}

impl LiveView {
    pub(super) async fn refresh(&self, app: &App) -> Result<Arc<str>, Problem> {
        let mut last = self.last.lock().await;
        if let Some((at, value)) = last.as_ref()
            && at.elapsed() < SNAPSHOT_REUSE
        {
            return Ok(value.clone());
        }
        // Release an expired frame before the database read, including when it fails.
        *last = None;
        let started = Instant::now();
        let frame: Arc<str> = snapshot(app, &self.view).await?.to_string().into();
        if frame.len() <= MAX_CACHED_SNAPSHOT_BYTES {
            *last = Some((started, frame.clone()));
        }
        Ok(frame)
    }
}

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
    let online = app.gateway.online();
    let status = page.status.as_ref().map(|value| match value {
        ServerStatus::Online => "online",
        ServerStatus::Offline => "offline",
        ServerStatus::Paused => "paused",
        ServerStatus::Pending => "pending",
    });
    let mut keys: Vec<(i32, i64, String, Hyphenated)> = sqlx::query_as(
        "WITH candidates AS (
            SELECT -priority AS sort_priority,enrolled_at,id,CASE
                WHEN NOT enabled THEN 'paused'
                WHEN last_seen_at IS NULL THEN 'pending'
                WHEN last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds')
                    AND id IN (SELECT value FROM json_each(?7)) THEN 'online'
                ELSE 'offline' END AS status
            FROM agent WHERE ready AND (?5='' OR instr(lower(name),?5)>0
                OR id IN (SELECT value FROM json_each(?6)))
         ), ranked AS (
            SELECT status<>'offline' AS rank,sort_priority,enrolled_at,id
            FROM candidates WHERE ?8 IS NULL OR status=?8
         )
         SELECT rank,sort_priority,enrolled_at,id FROM ranked
         WHERE ?1 IS NULL OR (rank,sort_priority,enrolled_at,id)>(?1,?2,?3,?4)
         ORDER BY rank,sort_priority,enrolled_at,id LIMIT ?9",
    )
    .bind(after.as_ref().map(|cursor| cursor.0))
    .bind(after.as_ref().map(|cursor| cursor.1))
    .bind(after.as_ref().map(|cursor| &cursor.2))
    .bind(after.as_ref().map(|cursor| cursor.3.hyphenated()))
    .bind(search)
    .bind(json!(host_matches))
    .bind(json!(online))
    .bind(status)
    .bind((SERVER_PAGE_SIZE + 1) as i64)
    .fetch_all(&app.db)
    .await?;
    let has_next = keys.len() > SERVER_PAGE_SIZE;
    keys.truncate(SERVER_PAGE_SIZE);
    let next = keys
        .last()
        .filter(|_| has_next)
        .map(|(rank, priority, enrolled, id)| {
            let cursor = ServerCursor(*rank, *priority, enrolled.clone(), id.into_uuid());
            URL_SAFE_NO_PAD.encode(json!(cursor).to_string())
        });
    let ids: Vec<_> = keys
        .into_iter()
        .map(|(_, _, _, id)| id.into_uuid())
        .collect();
    Ok(json!({"servers":server_rows(app, true, Some(&ids)).await?, "next_cursor":next}))
}

pub(super) async fn server_rows(
    app: &App,
    include_storage: bool,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Value>, sqlx::Error> {
    if ids.is_some_and(<[Uuid]>::is_empty) {
        return Ok(Vec::new());
    }
    let hosts = app.gateway.hosts(ids);
    let mut servers: Vec<Value> = sqlx::query_scalar(
        "SELECT json_object('id',id,'name',name,'priority',priority,'last_seen_at',last_seen_at,
            'enabled',json(iif(enabled,'true','false')),
            'online',json(iif(enabled AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds'),'true','false')),
            'agent_version',agent_version)
         FROM agent WHERE ready AND id IN (
            SELECT value FROM json_each(?1)
            UNION ALL SELECT id FROM agent WHERE ?1 IS NULL AND ready
         )
         ORDER BY (SELECT key FROM json_each(?1) WHERE value=agent.id),-priority,enrolled_at,id",
    )
    .bind(ids.map(Json))
    .fetch_all(&app.db)
    .await?;
    for server in &mut servers {
        let id = server["id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok());
        let inventory = id.and_then(|id| app.gateway.inventory(id));
        let live = id.and_then(|id| hosts.get(&id));
        let online = live.is_some() && server["online"] == true;
        let host = live
            .and_then(Option::as_deref)
            .map_or(&Value::Null, |sample| &sample["host"]);
        server["online"] = json!(online);
        server["cpu"] = host["cpu"].clone();
        server["memory"] = host["memory"].clone();
        server["uptime_seconds"] = if online {
            host["uptime_seconds"].clone()
        } else {
            Value::Null
        };
        server["network_rates"] = if online {
            network_rates(&host["network"])
        } else {
            Value::Null
        };
        if include_storage {
            server["ip_address"] = host["addresses"][0]["address"].clone();
            server["load"] = if online {
                host["load"].clone()
            } else {
                Value::Null
            };
            server["storage"] = storage_summary(&host["filesystems"]);
        }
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

fn network_rates(network: &Value) -> Value {
    let Some(links) = network.as_array() else {
        return Value::Null;
    };
    let eligible = links.iter().filter(|link| {
        charts::bandwidth_interface(link)
            && link["received"].as_u64().is_some_and(|bytes| bytes > 0)
            && link["transmitted"].as_u64().is_some_and(|bytes| bytes > 0)
    });
    json!({
        "receive_rate":charts::sum_rates(eligible.clone(), "receive_rate"),
        "transmit_rate":charts::sum_rates(eligible, "transmit_rate")
    })
}

fn storage_summary(filesystems: &Value) -> Value {
    let Some(disks) = filesystems.as_array().filter(|disks| !disks.is_empty()) else {
        return Value::Null;
    };
    let sum = |field: &str| {
        disks
            .iter()
            .filter_map(|disk| disk[field].as_u64().map(u128::from))
            .reduce(|total, bytes| total + bytes)
            .map(|total| {
                serde_json::Number::from_u128(total).unwrap_or_else(|| {
                    serde_json::Number::from_f64(total as f64).expect("finite byte count")
                })
            })
    };
    json!({
        "path":(disks.len() == 1).then(|| &disks[0]["path"]),
        "disks":disks.len(),
        "used":sum("used"),
        "capacity":sum("capacity"),
        "available":sum("available"),
    })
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
    let inventory = app.gateway.inventory(agent);
    let mut servers = container_servers(&app.db, &[agent]).await?;
    let server = servers.pop();
    let mut containers = container_rows(server.iter().zip(inventory.as_deref()), None);
    let limited = containers.len() > 500;
    containers.truncate(500);
    Ok(json!({
        "containers":containers,"limited":limited,"controls":app.gateway.controls(agent),
        "recreate":app.gateway.recreate(agent),"remove":app.gateway.remove_containers(agent),
        "prune":app.gateway.can_prune(agent),
        "auto_updates":settings::auto_updates(&app.db, agent).await?,
        "docker_summary":docker_summary(server.as_ref(), inventory.as_deref()),
        "docker_inventory_revision":inventory.map(|value| value.resource_revision),
    }))
}

fn docker_summary(server: Option<&ContainerServer>, inventory: Option<&LiveInventory>) -> Value {
    let updates_checked_at = server.and_then(|server| server.updates_checked_at.as_ref());
    if inventory.is_none() && updates_checked_at.is_none() {
        return Value::Null;
    }
    let items = inventory.and_then(|inventory| inventory.data["containers"].as_array());
    let updates = server.zip(items).map(|(server, items)| {
        items
            .iter()
            .filter(|item| server.image_update(item))
            .count()
    });
    json!({
        "images":inventory.map(|inventory| &inventory.data["resources"]["images_usage"]),
        "volumes":inventory.map(|inventory| &inventory.data["resources"]["volumes_usage"]),
        "running":items.map(|items| items.iter().filter(|item| item["state"] == "running").count()),
        "unhealthy":items.map(|items| items.iter().filter(|item| item["health"] == "unhealthy").count()),
        "total":items.map(Vec::len),
        "updates":updates,
        "updates_checked_at":updates_checked_at,
    })
}

#[derive(sqlx::FromRow)]
struct ContainerServer {
    id: Hyphenated,
    name: String,
    fresh: bool,
    updates_checked_at: Option<String>,
    updates: Json<HashMap<String, String>>,
}

impl ContainerServer {
    fn id(&self) -> Uuid {
        self.id.into_uuid()
    }

    fn image_update(&self, item: &Value) -> bool {
        item["id"]
            .as_str()
            .and_then(|id| self.updates.get(id))
            .is_some_and(|reference| item["image"].as_str() == Some(reference.as_str()))
    }
}

async fn container_servers(
    db: &sqlx::SqlitePool,
    ids: &[Uuid],
) -> Result<Vec<ContainerServer>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // Inventory stays in the gateway. Read only the metadata owned by the database.
    sqlx::query_as(
        "SELECT a.id,a.name,
            a.enabled AND coalesce(a.last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds'),false) AS fresh,
            strftime('%Y-%m-%dT%H:%M:%SZ',a.last_image_check_at,'unixepoch') AS updates_checked_at,
            (SELECT json_group_object(u.docker_id,u.reference) FROM image_update u
             WHERE u.agent_id=a.id AND u.checked_at>=unixepoch()-?2) AS updates
         FROM agent a WHERE a.ready AND a.id IN (SELECT value FROM json_each(?1))",
    )
    .bind(Json(ids))
    .bind(RESULT_TTL_SECONDS)
    .fetch_all(db)
    .await
}

fn container_rows<'a>(
    sources: impl IntoIterator<Item = (&'a ContainerServer, &'a LiveInventory)>,
    container: Option<&str>,
) -> Vec<Value> {
    let mut rows: Vec<_> = sources
        .into_iter()
        .flat_map(|(server, inventory)| {
            inventory.data["containers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(move |item| container.is_none_or(|id| item["id"] == id))
                .map(move |item| (server, item))
        })
        .collect();
    let compare = |(a, left): &(&ContainerServer, &Value),
                   (b, right): &(&ContainerServer, &Value)| {
        (
            a.name.as_str(),
            left["name"].as_str(),
            a.id(),
            left["id"].as_str(),
        )
            .cmp(&(
                b.name.as_str(),
                right["name"].as_str(),
                b.id(),
                right["id"].as_str(),
            ))
    };
    // Keep one extra row so clients can tell whether the 500-row list was truncated.
    const LIMIT: usize = 501;
    if rows.len() > LIMIT {
        rows.select_nth_unstable_by(LIMIT, compare);
        rows.truncate(LIMIT);
    }
    rows.sort_unstable_by(compare);
    rows.into_iter()
        .map(|(server, item)| {
            let mut row = item.clone();
            row["agent"] = json!(server.id());
            row["server_name"] = json!(server.name);
            row["image_update"] = json!(server.image_update(item));
            row["fresh"] = json!(server.fresh);
            row
        })
        .collect()
}

async fn container_list(
    app: &App,
    agent: Option<Uuid>,
    container: Option<&str>,
) -> Result<Vec<Value>, sqlx::Error> {
    let inventories: HashMap<_, _> = match agent {
        Some(id) => app
            .gateway
            .inventory(id)
            .map(|value| (id, value))
            .into_iter()
            .collect(),
        None => app.gateway.inventories().into_iter().collect(),
    };
    let ids: Vec<_> = inventories.keys().copied().collect();
    let servers = container_servers(&app.db, &ids).await?;
    Ok(container_rows(
        servers
            .iter()
            .filter_map(|server| Some((server, inventories.get(&server.id())?.as_ref()))),
        container,
    ))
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
        'availability',(SELECT avg(success)*100 FROM metrics.probe_result WHERE probe_id=p.id AND NOT pending
            AND observed_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-24 hours')))
        FROM uptime_probe p LEFT JOIN agent a ON a.id=p.agent_id ORDER BY p.name,p.id",
    )
    .bind(selected)
    .bind(json!(online))
    .fetch_all(&app.db)
    .await?;
    let now = Utc::now();
    let mut checks: HashMap<String, Vec<HeartbeatCheck>> = HashMap::new();
    for row in uptime_heartbeat::candidates(&app.db, None, LIST_HEARTBEAT_SLOTS as i64).await? {
        checks
            .entry(row.probe_id.clone())
            .or_default()
            .push(row.into());
    }
    uptime_heartbeat::apply_heartbeats(&mut probes, &checks, now);
    for probe in &mut probes {
        probe["last_checked_timestamp"] =
            display_timestamp(&probe["last_checked_at"], display_zone);
    }
    let heartbeat_slots = if let Some(id) = probe {
        let checks: Vec<HeartbeatCheck> =
            uptime_heartbeat::candidates(&app.db, Some(id), DETAIL_HEARTBEAT_SLOTS as i64)
                .await?
                .into_iter()
                .map(HeartbeatCheck::from)
                .collect();
        let selected_id = json!(id);
        probes
            .iter()
            .find(|item| item["id"] == selected_id)
            .map(|selected| {
                uptime_heartbeat::selected_heartbeat_slots(
                    selected,
                    &checks,
                    now,
                    DETAIL_HEARTBEAT_SLOTS,
                )
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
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
        json!({"probes":probes,"history":history,"heartbeat_slots":heartbeat_slots,"push_url":push_url,"uptime_events":events,"uptime_summary":summary,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shared_snapshot_is_released_with_the_last_subscription() {
        let registry = LiveSnapshots::default();
        let first = registry.subscribe(View::Docker { agent: None });
        let second = registry.subscribe(View::Docker { agent: None });
        let other = registry.subscribe(View::Docker {
            agent: Some(Uuid::nil()),
        });
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!Arc::ptr_eq(&first, &other));
        let frame: Arc<str> = "{}".into();
        *first.last.lock().await = Some((Instant::now(), frame.clone()));

        drop(first);
        assert_eq!(Arc::strong_count(&frame), 2);
        drop(second);
        assert_eq!(Arc::strong_count(&frame), 1);
        let replacement = registry.subscribe(View::Docker { agent: None });
        assert!(replacement.last.lock().await.is_none());
        assert_eq!(registry.views.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn docker_snapshot_matches_only_current_image_checks() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready,last_seen_at,last_image_check_at)
             VALUES (?1,'Fixture',X'01',true,strftime('%Y-%m-%dT%H:%M:%f000Z','now'),unixepoch())",
        )
        .bind(agent.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO image_update (agent_id,docker_id,reference,checked_at)
             VALUES (?1,'same','redis:8',unixepoch()-3540),
                    (?1,'changed','redis:7',unixepoch()),
                    (?1,'expired','redis:8',unixepoch()-4260)",
        )
        .bind(agent.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        let servers = container_servers(&db, &[agent]).await.unwrap();
        let inventory = LiveInventory {
            data: json!({"containers":[
                {"id":"same","name":"redis1","image":"redis:8","state":"running"},
                {"id":"changed","name":"redis2","image":"redis:8","state":"running"},
                {"id":"expired","name":"redis3","image":"redis:8","state":"exited"}
            ]}),
            resource_revision: Uuid::new_v4(),
        };
        let rows = container_rows(servers.iter().map(|server| (server, &inventory)), None);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["fresh"], true);
        assert_eq!(rows[0]["image_update"], true);
        assert_eq!(rows[1]["image_update"], false);
        assert_eq!(rows[2]["image_update"], false);
        let summary = docker_summary(servers.first(), Some(&inventory));
        assert_eq!(summary["running"], 2);
        assert_eq!(summary["updates"], 1);
        assert!(summary["updates_checked_at"].is_string());
    }
}
