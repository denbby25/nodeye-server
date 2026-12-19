use nodeye_monitoring::docker::{InventoryPage, reference_key};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{App, auth::Problem, gateway::Gateway, image_updates::RESULT_TTL_SECONDS, logging};

pub(crate) use nodeye_monitoring::docker::Inventory;

pub(crate) fn container_label(gateway: &Gateway, agent: Uuid, id: &str) -> String {
    if !nodeye_monitoring::docker::exact_docker_id(id) {
        return "with invalid ID".to_owned();
    }
    let inventory = gateway.known_inventory(agent);
    let name = inventory
        .as_ref()
        .and_then(|inventory| inventory.data["containers"].as_array())
        .and_then(|containers| containers.iter().find(|item| item["id"] == id))
        .and_then(|item| item["name"].as_str());
    logging::resource(id, name)
}

pub async fn inventory(
    app: &App,
    agent: Uuid,
    kind: Inventory,
    mobile: bool,
    search: Option<&str>,
    pagination: Option<InventoryPage>,
) -> Result<Value, Problem> {
    let key = match kind {
        Inventory::Containers => return Err(Problem::INVALID),
        Inventory::Volumes => "volumes",
        Inventory::Images => "images",
        Inventory::Networks => "networks",
    };
    let Some(inventory) = app.gateway.inventory(agent) else {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND ready)",
        )
        .bind(agent.hyphenated())
        .fetch_one(&app.db)
        .await?;
        return if exists {
            Ok(Value::Null)
        } else {
            Err(Problem::MISSING)
        };
    };
    let mut data = inventory.data["resources"][key].clone();
    let mut page_info = None;
    if matches!(kind, Inventory::Images)
        && let Some(items) = data.get_mut("items").and_then(Value::as_array_mut)
    {
        let search = search.unwrap_or_default().trim().to_lowercase();
        items.retain(|item| {
            nodeye_monitoring::views::inventory_item_matches(item, &["id", "name"], &search)
        });
        if let Some(pagination) = pagination {
            let (range, page, more) = pagination.rows(items.len());
            items.truncate(range.end);
            items.drain(..range.start);
            page_info = Some((page, more));
        }
        let updates = if items.is_empty() {
            Vec::new()
        } else {
            image_updates(app, agent, &inventory.data["containers"]).await?
        };
        for item in items {
            if let Some((id, tag)) = item["id"].as_str().zip(item["name"].as_str()) {
                item["update_available"] = json!(updates.iter().any(|(_, image, reference)| {
                    image == id && reference_key(reference) == reference_key(tag)
                }));
            }
        }
    }
    if let Some((page, more)) = page_info {
        data["page"] = json!(page);
        data["has_more"] = json!(more);
    }
    Ok(if mobile {
        nodeye_monitoring::views::mobile_docker_inventory(data, &kind)
    } else {
        data
    })
}

async fn image_updates(
    app: &App,
    agent: Uuid,
    containers: &Value,
) -> Result<Vec<(String, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.docker_id,c.value->>'image_id',u.reference FROM agent a
         CROSS JOIN json_each(?2) c
         JOIN image_update u ON u.agent_id=a.id AND u.docker_id=c.value->>'id'
            AND u.reference=c.value->>'image' AND u.checked_at>=unixepoch()-?3
         WHERE a.id=?1 AND a.ready AND a.enabled AND c.value->>'image_id' IS NOT NULL
         ORDER BY u.docker_id",
    )
    .bind(agent.hyphenated())
    .bind(sqlx::types::Json(containers))
    .bind(RESULT_TTL_SECONDS)
    .fetch_all(&app.db)
    .await
}

pub async fn image_update_target(
    app: &App,
    agent: Uuid,
    image: &str,
    tag: &str,
) -> Result<(String, String), Problem> {
    if tag.is_empty() || tag.len() > 512 || !app.gateway.can_check_images(agent) {
        return Err(Problem::INVALID);
    }
    let tag = reference_key(tag);
    let inventory = app.gateway.inventory(agent).ok_or(Problem::OFFLINE)?;
    image_updates(app, agent, &inventory.data["containers"])
        .await?
        .into_iter()
        .find(|(_, id, reference)| id == image && reference_key(reference) == tag)
        .map(|(container, _, reference)| (container, reference))
        .ok_or(Problem::MISSING)
}
