use anyhow::Context as _;

static UTS_LOGIN_URL: &str = "https://utslogin.nlm.nih.gov/cas/v1";
static UTS_REST_URL: &str = "https://uts-ws.nlm.nih.gov/rest";
static UTS_SERVICE: &str = "http://umlsks.nlm.nih.gov";

async fn get_tgt(client: &reqwest::Client, api_key: &str) -> anyhow::Result<String> {
    let resp = client
        .post(format!("{UTS_LOGIN_URL}/api-key"))
        .form(&[("apikey", api_key)])
        .send()
        .await?;
    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .context("TGT response missing Location header")?
        .to_str()?;
    let tgt = location
        .rsplit('/')
        .next()
        .context("Cannot parse TGT from Location header")?
        .to_string();
    Ok(tgt)
}

async fn get_ticket(client: &reqwest::Client, tgt: &str) -> anyhow::Result<String> {
    let resp = client
        .post(format!("{UTS_LOGIN_URL}/tickets/{tgt}"))
        .form(&[("service", UTS_SERVICE)])
        .send()
        .await?;
    Ok(resp.text().await?)
}

#[derive(serde::Deserialize)]
struct SearchResults {
    result: SearchResult,
}

#[derive(serde::Deserialize)]
struct SearchResult {
    results: Vec<SearchResultItem>,
}

#[derive(serde::Deserialize)]
struct SearchResultItem {
    ui: String,
}

pub async fn search_uts(api_key: &str, query: &str) -> anyhow::Result<Vec<String>> {
    let client = reqwest::Client::new();
    let tgt = get_tgt(&client, api_key).await?;
    let mut cuis = Vec::new();
    for page in 1.. {
        let ticket = get_ticket(&client, &tgt).await?;
        let resp: SearchResults = client
            .get(format!("{UTS_REST_URL}/search/current"))
            .query(&[
                ("ticket", ticket.as_str()),
                ("string", query),
                ("pageSize", "100"),
                ("pageNumber", &page.to_string()),
            ])
            .send()
            .await?
            .json()
            .await?;
        let results = resp.result.results;
        if results.is_empty() {
            break;
        }
        for item in results {
            if item.ui != "NONE" {
                cuis.push(item.ui);
            }
        }
    }
    Ok(cuis)
}
