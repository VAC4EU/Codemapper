use std::sync::Arc;

use axum::Router;
use axum::http::header;
use axum::response::Html;
use axum::routing::get;
use utoipa::OpenApi;

use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};

#[derive(OpenApi)]
#[openapi(
    nest(
        (path = "/lookup", api = super::code_mapper::LookupDoc, tags = []),
        (path = "/session", api = super::session::ApiDoc, tags = []),
        (path = "/vocabularies", api = super::vocabularies::ApiDoc, tags = []),
    ),
    modifiers(&SessionCookie)
)]
struct ApiDoc;

struct SessionCookie;

impl utoipa::Modify for SessionCookie {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_default()
            .add_security_scheme(
                "session",
                SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("session"))),
            );
    }
}

pub fn router(api_base_url: &str) -> anyhow::Result<Router> {
    let mut doc = ApiDoc::openapi();
    doc.merge(super::code_mapper::ServerInfoDoc::openapi());
    if !api_base_url.is_empty() {
        doc.servers = Some(vec![utoipa::openapi::Server::new(api_base_url)]);
    }
    let openapi_json = Arc::new(serde_json::to_string(&doc)?);
    let swagger_html = Arc::new(swagger_html(&format!(
        "{api_base_url}/api-docs/openapi.json"
    )));

    Ok(Router::new()
        .route(
            "/api-docs/openapi.json",
            get(move || {
                let json = openapi_json.clone();
                async move {
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        (*json).clone(),
                    )
                }
            }),
        )
        .route(
            "/swagger-ui",
            get(move || {
                let html = swagger_html.clone();
                async move { Html((*html).clone()) }
            }),
        ))
}

fn swagger_html(openapi_url: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
  <head>
    <title>comap API</title>
    <link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist/swagger-ui.css">
  </head>
  <body>
    <div id="swagger-ui"></div>
    <script src="https://unpkg.com/swagger-ui-dist/swagger-ui-bundle.js"></script>
    <script>
      window.ui = SwaggerUIBundle({{ url: '{openapi_url}', dom_id: '#swagger-ui' }});
    </script>
  </body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use utoipa::OpenApi;

    #[test]
    fn schema_refs_resolve() {
        let doc = super::ApiDoc::openapi();
        let schemas = &doc.components.as_ref().unwrap().schemas;
        let json = doc.to_json().unwrap();
        for part in json.split("\"#/components/schemas/").skip(1) {
            let name = &part[..part.find('"').unwrap()];
            assert!(schemas.contains_key(name), "unresolved schema {name}");
        }
    }
}
