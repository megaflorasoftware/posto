//! Fetches images on the web for GPUI, which comes without an HTTP client.

use anyhow::{bail, Result};
use gpui_kit::http_client::{http::HeaderValue, AsyncBody, HttpClient, Request, Response, Url};
use gpui_kit::App;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

struct WebImages(reqwest::Client);

pub fn init(cx: &mut App) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build();
    match client {
        Ok(client) => cx.set_http_client(Arc::new(WebImages(client))),
        Err(error) => log::warn!("images on the web won't be shown: {error}"),
    }
}

impl HttpClient for WebImages {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = Result<Response<AsyncBody>>> + Send>> {
        let client = self.0.clone();
        Box::pin(async move {
            if request.method() != "GET" {
                bail!("only images are fetched this way");
            }
            let url = request.uri().to_string();
            let fetch = async move {
                let response = client.get(url).send().await?;
                let status = response.status().as_u16();
                anyhow::Ok((status, response.bytes().await?))
            };
            let (status, bytes) = posto_backend::runtime::spawn(fetch).await??;
            Ok(Response::builder()
                .status(status)
                .body(AsyncBody::from_bytes(bytes))?)
        })
    }
}
