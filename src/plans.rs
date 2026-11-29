use std::{error::Error, time::Duration};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use sqlx::{SqlitePool, types::Json};
use tokio::time;
use url::Url;

const MAX_CATALOG_BYTES: usize = 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: i64,
    code: String,
    name: String,
    description: String,
    price: Number,
    billing: Billing,
    server_count: Option<i32>,
    uptime_monitoring: bool,
    push_notifications: bool,
    featured: bool,
    app_store_product_id: Option<String>,
    button_name: String,
    redirect_to: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Billing {
    Free,
    Monthly,
    OneTime,
}

pub async fn refresh(db: SqlitePool, client: Client, endpoint: Url) {
    let mut ticks = time::interval(Duration::from_secs(5 * 60));
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut failed = false;
    loop {
        ticks.tick().await;
        match sync_catalog(&db, &client, &endpoint).await {
            Ok(count) if failed => log::info!("Cloud plan refresh resumed ({count} plans)"),
            Ok(count) => log::debug!("Refreshed cloud plan catalog ({count} plans)"),
            Err(error) => {
                log::warn!("Could not refresh cloud plans: {error}");
                failed = true;
                continue;
            }
        }
        failed = false;
    }
}

async fn sync_catalog(
    db: &SqlitePool,
    client: &Client,
    endpoint: &Url,
) -> Result<usize, Box<dyn Error>> {
    let mut response = client
        .get(endpoint.clone())
        .send()
        .await
        .map_err(reqwest::Error::without_url)?
        .error_for_status()
        .map_err(reqwest::Error::without_url)?;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        if body.len() + chunk.len() > MAX_CATALOG_BYTES {
            return Err("cloud plan catalog exceeds the size limit".into());
        }
        body.extend_from_slice(&chunk);
    }
    let plans: Vec<Plan> = serde_json::from_slice(&body)?;
    replace_catalog(db, &plans).await?;
    Ok(plans.len())
}

async fn replace_catalog(db: &SqlitePool, plans: &[Plan]) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM cloud_plan")
        .execute(&mut *tx)
        .await?;
    for (position, plan) in plans.iter().enumerate() {
        sqlx::query("INSERT INTO cloud_plan (cloud_id, display_order, data) VALUES (?1, ?2, ?3)")
            .bind(plan.id)
            .bind(position as i64)
            .bind(Json(plan))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub async fn list(db: &SqlitePool) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar("SELECT data FROM cloud_plan ORDER BY display_order")
        .fetch_all(db)
        .await
}
