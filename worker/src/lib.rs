mod ai;
mod auth;
mod db;
mod http;
mod models;
mod og;
mod seo;
mod thread_tokens;

use worker::*;

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    let url = req.url()?;
    let path = url.path().to_owned();
    let method = req.method().to_string();
    let started = js_sys::Date::now();

    let response = if path.starts_with("/api") || path.starts_with("/media") {
        http::route(req, env.clone(), &ctx).await?
    } else if http::is_static_asset_path(&path) {
        http::assets(req, &env).await?
    } else {
        http::public_web_or_seo(req, env.clone()).await?
    };

    let elapsed = js_sys::Date::now() - started;
    let status = response.status_code();
    let route = http::normalize_route(&path);
    if let Ok(db) = db::Db::new(&env) {
        ctx.wait_until(async move {
            let _ = db.record_metric(&route, &method, status, elapsed).await;
        });
    }
    Ok(response)
}

pub async fn drain_ai_queue(env: Env, max_jobs: usize) {
    let Ok(db) = db::Db::new(&env) else { return };
    for _ in 0..max_jobs {
        let Ok(Some(request)) = db.claim_next_ai_request().await else {
            break;
        };
        match ai::process(&db, &request.id).await {
            Ok(outcome) => {
                if let Some((language, metadata)) = outcome.metadata {
                    let _ = db
                        .apply_ai_metadata(
                            &request.document_id,
                            &request.source_revision_id,
                            &language,
                            &serde_json::to_string(&metadata).unwrap_or_default(),
                        )
                        .await;
                }
                if let Some((language, title, content, metadata)) = outcome.translation {
                    let _ = db
                        .apply_ai_translation(
                            &request.document_id,
                            &request.source_revision_id,
                            &language,
                            &title,
                            &content,
                            &serde_json::to_string(&metadata).unwrap_or_default(),
                        )
                        .await;
                }
                let _ = db
                    .complete_ai_request(
                        &request.id,
                        &outcome.summary,
                        outcome.request_id.as_deref(),
                    )
                    .await;
            }
            Err(error) => {
                let _ = db
                    .fail_ai_request(&request.id, &error.message, error.request_id.as_deref())
                    .await;
            }
        }
    }
}

#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    drain_ai_queue(env, 3).await;
}
