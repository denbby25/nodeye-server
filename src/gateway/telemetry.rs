use chrono::{DateTime, Utc};
use prost_types::Timestamp;
use serde_json::{Value, json};
use sqlx::{Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use crate::protocol as wire;

pub(super) async fn record_gap(
    db: &SqlitePool,
    agent: Uuid,
    boot: Uuid,
    first: i64,
    last: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    cursor(&mut tx, agent, boot, last).await?;
    sqlx::query(
        "INSERT INTO metrics.telemetry_gap (agent_id, boot_id, first_sequence, last_sequence)
         VALUES (?1,?2,?3,?4) ON CONFLICT (agent_id,boot_id,first_sequence) DO NOTHING",
    )
    .bind(agent.hyphenated())
    .bind(boot.hyphenated())
    .bind(first)
    .bind(last)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

async fn cursor(
    tx: &mut Transaction<'_, Sqlite>,
    agent: Uuid,
    boot: Uuid,
    sequence: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO agent_cursor (agent_id,boot_id,acknowledged) VALUES (?1,?2,?3)
        ON CONFLICT (agent_id,boot_id) DO UPDATE SET acknowledged=EXCLUDED.acknowledged, updated_at=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')")
        .bind(agent.hyphenated()).bind(boot.hyphenated()).bind(sequence).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn accept_metrics(
    db: &SqlitePool,
    agent: Uuid,
    boot: Uuid,
    sequence: i64,
    batch: wire::MetricBatch,
) -> Result<Option<Value>, sqlx::Error> {
    let observed = when(batch.observed_at)
        .filter(|time| *time <= Utc::now() + chrono::TimeDelta::minutes(1))
        .unwrap_or_else(Utc::now);
    let publish = sequence > 0 && observed >= Utc::now() - chrono::TimeDelta::seconds(10);
    let mut tx = db.begin().await?;
    if publish {
        sqlx::query("UPDATE agent SET last_seen_at=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now') WHERE id=?1 AND enabled")
            .bind(agent.hyphenated())
            .execute(&mut *tx)
            .await?;
    }
    cursor(&mut tx, agent, boot, sequence).await?;
    tx.commit().await?;
    Ok(publish.then(|| metric_data(batch, observed)))
}

pub(super) fn metric_data(batch: wire::MetricBatch, observed: DateTime<Utc>) -> Value {
    json!({
        "observed_at": observed,
        "docker_available":batch.docker_inventory_available,
        "host": batch.host.map(|host| json!({
            "cpu":host.cpu_percent,"memory":memory(host.memory),"network":network(host.network),
            "uptime_seconds":host.uptime_seconds,
            "load":host.load.map(|load| json!({
                "one_minute":load.one_minute,"five_minutes":load.five_minutes,"fifteen_minutes":load.fifteen_minutes
            })),
            "swap":memory(host.swap),
            "root_disk":host.root_disk.map(|disk| json!({
                "read_rate":disk.read_bytes_per_second,"write_rate":disk.write_bytes_per_second
            })),
            "addresses":host.addresses.into_iter().take(32).filter_map(|item| {
                let address = item.address.parse::<std::net::IpAddr>().ok()?;
                (item.interface.len() <= 64).then(|| json!({
                    "interface":item.interface,"address":address.to_string()
                }))
            }).collect::<Vec<_>>(),
            "filesystems":host.filesystems.into_iter().map(|disk| json!({
                "path":disk.path,"capacity":disk.capacity_bytes,"used":disk.used_bytes,"available":disk.available_bytes
            })).collect::<Vec<_>>()
        })),
        "containers":batch.containers.into_iter().map(|item| json!({
            "id":item.docker_id,"name":item.name,"cpu":item.cpu_percent,"host_cpu_percent":item.host_cpu_percent,
            "memory":memory(item.memory),"network":network(item.network),
            "block_io":item.block_io.map(|io| json!({"read":io.read_bytes,"write":io.write_bytes}))
        })).collect::<Vec<_>>()
    })
}

pub(super) fn inventory(value: wire::InventorySnapshot) -> Value {
    json!({
        "observed_at":when(value.observed_at),
        "docker_host":value.docker_host.map(|host| json!({
            "name":host.name,"os":host.operating_system,"engine":host.engine_version,"cpus":host.logical_cpus
        })),
        "resources": value.resources.map(|resources| json!({
            "volumes": resource_list(resources.volumes),
            "images": resource_list(resources.images),
            "networks": resource_list(resources.networks),
            "images_usage": usage(resources.images_usage), "volumes_usage": usage(resources.volumes_usage)
        })),
        "containers":value.containers.into_iter().map(|item| json!({
            "id":item.docker_id,"name":item.name,"image":item.image_reference,"image_id":item.image_id,
            "state":wire::ContainerState::try_from(item.state).unwrap_or_default().as_str_name().trim_start_matches("CONTAINER_STATE_").to_ascii_lowercase(),
            "health":wire::ContainerHealth::try_from(item.health).unwrap_or_default().as_str_name().trim_start_matches("CONTAINER_HEALTH_").to_ascii_lowercase(),
            "started_at":when(item.started_at),"exit_code":item.exit_code,"restart_count":item.restart_count,
            "addresses":item.addresses.into_iter().filter_map(|address| {
                let ip = address.ip.parse::<std::net::IpAddr>().ok()?;
                (!ip.is_unspecified()).then(|| json!({"network":address.network,"ip":ip.to_string()}))
            }).collect::<Vec<_>>(),
            "ports":item.ports.into_iter().filter_map(|port| {
                let ip = port.ip.parse::<std::net::IpAddr>().ok()?;
                (port.port > 0 && port.port <= u16::MAX as u32 && matches!(port.protocol.as_str(), "" | "tcp" | "udp" | "sctp"))
                    .then(|| json!({"ip":ip.to_string(),"port":port.port,"protocol":port.protocol}))
            }).collect::<Vec<_>>()
        })).collect::<Vec<_>>()
    })
}

fn usage(value: Option<wire::DockerUsage>) -> Option<Value> {
    value.map(|usage| {
        json!({
            "unused":usage.unused,
            "reclaimable_bytes":usage.reclaimable_bytes,
            "reclaimable_max_bytes":usage.reclaimable_max_bytes,
        })
    })
}

fn resource_list(value: Option<wire::DockerResourceList>) -> Option<Value> {
    value.map(|list| {
        json!({
            "limited": list.limited || list.items.len() > 250,
            "items": list.items.into_iter().take(250).map(|item| json!({
                "id":item.id,"name":item.name,"driver":item.driver,"scope":item.scope,
                "size":item.size_bytes,"unused":item.unused,"containers":item.containers,
                "mountpoint":(!item.mountpoint.is_empty()).then_some(item.mountpoint),
                "pools":item.pools.into_iter().map(|pool| json!({
                    "subnet":(!pool.subnet.is_empty()).then_some(pool.subnet),
                    "gateway":(!pool.gateway.is_empty()).then_some(pool.gateway)
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        })
    })
}

fn memory(value: Option<wire::MemoryMetrics>) -> Option<Value> {
    value.map(|memory| json!({"used":memory.used_bytes,"capacity":memory.capacity_bytes}))
}

fn network(value: Option<wire::NetworkMetrics>) -> Option<Vec<Value>> {
    value.map(|network| network.interfaces.into_iter().map(|interface| json!({
        "name":interface.name,"received":interface.received_bytes,"transmitted":interface.transmitted_bytes,
        "receive_rate":interface.receive_bytes_per_second,"transmit_rate":interface.transmit_bytes_per_second,
        "link_speed":interface.link_bits_per_second
    })).collect())
}

pub(super) fn when(value: Option<Timestamp>) -> Option<DateTime<Utc>> {
    let value = value?;
    DateTime::from_timestamp(value.seconds, u32::try_from(value.nanos).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[test]
    fn forwards_reported_docker_addresses_and_allows_missing_fields() {
        let view = inventory(wire::InventorySnapshot {
            containers: vec![
                wire::ContainerRecord {
                    addresses: vec![wire::ContainerAddress {
                        network: "bridge".into(),
                        ip: "fd00::2".into(),
                    }],
                    ..Default::default()
                },
                wire::ContainerRecord::default(),
            ],
            resources: Some(wire::DockerResources {
                networks: Some(wire::DockerResourceList {
                    items: vec![wire::DockerResource {
                        pools: vec![wire::DockerNetworkPool {
                            subnet: "fd00::/64".into(),
                            gateway: "fd00::1".into(),
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(
            view["containers"][0]["addresses"],
            json!([{"network":"bridge","ip":"fd00::2"}])
        );
        assert_eq!(view["containers"][1]["addresses"], json!([]));
        assert_eq!(
            view["resources"]["networks"]["items"][0]["pools"],
            json!([{"subnet":"fd00::/64","gateway":"fd00::1"}])
        );
    }

    #[tokio::test]
    async fn records_gap_and_cursor_atomically_by_enrollment_and_boot() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        let boot = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?,'Host',X'01',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        let sample = wire::MetricBatch {
            observed_at: Some(Timestamp::from(std::time::SystemTime::now())),
            ..Default::default()
        };
        assert!(
            accept_metrics(&db, agent, boot, 1, sample.clone())
                .await
                .unwrap()
                .is_some()
        );
        assert!(record_gap(&db, agent, boot, 2, 4).await.is_err());
        let cursor: i64 = sqlx::query_scalar("SELECT acknowledged FROM agent_cursor")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(cursor, 1);

        sqlx::raw_sql(
            "ATTACH DATABASE ':memory:' AS metrics;
            CREATE TABLE metrics.telemetry_gap (
                agent_id TEXT, boot_id TEXT, first_sequence INTEGER, last_sequence INTEGER,
                PRIMARY KEY (agent_id, boot_id, first_sequence)
            );",
        )
        .execute(&db)
        .await
        .unwrap();
        record_gap(&db, agent, boot, 2, 4).await.unwrap();
        accept_metrics(&db, agent, Uuid::new_v4(), 1, sample)
            .await
            .unwrap();
        let cursors: Vec<i64> =
            sqlx::query_scalar("SELECT acknowledged FROM agent_cursor ORDER BY acknowledged")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(cursors, [1, 4]);
        let gap: (i64, i64) =
            sqlx::query_as("SELECT first_sequence,last_sequence FROM metrics.telemetry_gap")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(gap, (2, 4));
    }
}
