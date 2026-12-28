use std::collections::{BTreeSet, HashMap};

use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

use comap_app::db::AppPool;
use comap_app::model::mapping;
use comap_server::code_mapper::Lookup;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("test_mapping=DEBUG"));
    tracing_subscriber::fmt()
        .without_time()
        .with_env_filter(filter)
        .init();

    let app_database_url = std::env::var("APP_DATABASE_URL").expect("APP_DATABASE_URL must be set");
    let codemapper_pool = PgPool::connect(&app_database_url).await?;

    let comap_db_url = std::env::var("COMAP_DATABASE_URL").expect("COMAP_DATABASE_URL must be set");
    let comap_pool = comap_codes::CodesPool::connect(&comap_db_url).await?;

    let mapping = AppPool::new(codemapper_pool)
        .latest_revision("aYHMJxxnJL8")
        .await?
        .ok_or_else(|| anyhow::anyhow!("mapping not found"))?
        .into_latest()?
        .mapping;
    let cuis: Vec<String> = mapping.concepts.keys().map(|k| k.to_string()).collect();
    let voc_ids: Vec<comap_shared::VocabularyId> = mapping
        .vocabularies
        .iter()
        .filter(|(_, voc)| !voc.custom)
        .map(|(id, _)| id.clone())
        .collect();
    let mut codes_conn = comap_pool.acquire().await?;
    let concepts = Lookup::new(&mut codes_conn)
        .concepts_codes(&cuis, &voc_ids, None)
        .await?
        .concepts;

    for (cui, orig) in mapping.concepts.iter() {
        let cui = cui.as_str();
        let orig_codes = codes_by_vocab(&orig.codes);
        match concepts.get(cui) {
            None => {
                println!("MISSING {cui} ({})", orig.name.as_deref().unwrap_or("?"));
            }
            Some(compat) => {
                let compat_codes: HashMap<&str, BTreeSet<&str>> = compat
                    .codes
                    .iter()
                    .map(|(voc_id, codes)| {
                        (voc_id.as_str(), codes.keys().map(|c| c.as_str()).collect())
                    })
                    .collect();
                for voc in voc_ids.iter() {
                    let orig_set = orig_codes.get(voc.as_str());
                    let compat_set = compat_codes.get(voc.as_str());
                    match (orig_set, compat_set) {
                        (None, None) => {}
                        (Some(o), Some(c)) if o == c => {}
                        (o, c) => {
                            let fmt = |s: Option<&BTreeSet<&str>>| {
                                s.map(|s| s.iter().cloned().collect::<Vec<_>>().join(","))
                                    .unwrap_or_else(|| "-".into())
                            };
                            println!("DIFF {cui} {voc}: orig=[{}] comap=[{}]", fmt(o), fmt(c));
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn codes_by_vocab(codes: &mapping::ConceptLinks) -> HashMap<&str, BTreeSet<&str>> {
    codes
        .iter()
        .map(|(voc, ids)| (voc.as_str(), ids.keys().map(|s| s.as_str()).collect()))
        .collect()
}
