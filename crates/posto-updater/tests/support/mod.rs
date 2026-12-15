//! A feed served from 127.0.0.1 and a throwaway signing key, so the tests
//! run the real HTTP and signature code without touching GitHub.

#![allow(dead_code)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
};

use base64::Engine;
use flate2::{write::GzEncoder, Compression};

#[derive(Clone)]
pub enum Route {
    Ok(Vec<u8>),
    NoContent,
    /// Announces the whole body's length, sends `sent` bytes, then hangs up.
    Truncated {
        body: Vec<u8>,
        sent: usize,
    },
}

#[derive(Clone, Default)]
pub struct Server {
    port: u16,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
}

impl Server {
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server {
            port: listener.local_addr().unwrap().port(),
            ..Server::default()
        };
        let handle = server.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handle = handle.clone();
                thread::spawn(move || handle.serve(stream));
            }
        });
        server
    }

    pub fn route(&self, path: &str, route: Route) {
        self.routes.lock().unwrap().insert(path.to_string(), route);
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    fn serve(&self, mut stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() {
            return;
        }
        loop {
            let mut header = String::new();
            match reader.read_line(&mut header) {
                Ok(0) | Err(_) => return,
                Ok(_) if header == "\r\n" => break,
                Ok(_) => {}
            }
        }
        let path = request_line.split(' ').nth(1).unwrap_or("/").to_string();
        *self.hits.lock().unwrap().entry(path.clone()).or_default() += 1;
        let route = self.routes.lock().unwrap().get(&path).cloned();
        let (status, body, sent) = match route {
            Some(Route::Ok(body)) => ("200 OK", body.clone(), body.len()),
            Some(Route::NoContent) => ("204 No Content", Vec::new(), 0),
            Some(Route::Truncated { body, sent }) => ("200 OK", body, sent),
            None => ("404 Not Found", Vec::new(), 0),
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body[..sent]);
        let _ = stream.flush();
    }
}

/// A minisign key pair made for one test, encoded as Tauri encodes them.
pub struct Key {
    pub public: String,
    secret: minisign::SecretKey,
}

impl Key {
    pub fn generate() -> Key {
        let minisign::KeyPair { pk, sk } =
            minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        Key {
            public: b64(pk.to_box().unwrap().to_string().as_bytes()),
            secret: sk,
        }
    }

    /// Signs as tauri-cli does: a trusted comment with the file name and
    /// version, and the signature file base64 encoded.
    pub fn sign(&self, data: &[u8], file: &str, version: &str) -> String {
        let trusted = format!("timestamp:1700000000\tfile:{file}\tversion:{version}");
        let signature = minisign::sign(
            None,
            &self.secret,
            std::io::Cursor::new(data),
            Some(&trusted),
            Some("signature from tauri secret key"),
        )
        .unwrap();
        b64(signature.to_string().as_bytes())
    }
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A `.app.tar.gz` like tauri-bundler's: one `Posto.app` folder at the root.
pub fn app_archive(version: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let dir = |tar: &mut tar::Builder<_>, path: &str| {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_mode(0o755);
        header.set_size(0);
        tar.append_data(&mut header, path, std::io::empty())
            .unwrap();
    };
    let file = |tar: &mut tar::Builder<_>, path: &str, mode: u32, data: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_mode(mode);
        header.set_size(data.len() as u64);
        tar.append_data(&mut header, path, data).unwrap();
    };
    dir(&mut tar, "Posto.app/");
    dir(&mut tar, "Posto.app/Contents/");
    dir(&mut tar, "Posto.app/Contents/MacOS/");
    file(
        &mut tar,
        "Posto.app/Contents/Info.plist",
        0o644,
        info_plist(version).as_bytes(),
    );
    file(
        &mut tar,
        "Posto.app/Contents/MacOS/posto",
        0o755,
        b"new binary",
    );
    tar.into_inner().unwrap().finish().unwrap()
}

/// An archive whose one entry climbs out of the app folder. Written with a
/// raw header, because the tar crate refuses to create such paths.
pub fn escaping_archive() -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let data = b"escaped";
    let mut header = tar::Header::new_gnu();
    let name = b"Posto.app/../../escaped";
    header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name);
    header.set_mode(0o644);
    header.set_size(data.len() as u64);
    header.set_cksum();
    tar.append(&header, &data[..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

pub fn info_plist(version: &str) -> String {
    format!("<plist><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>")
}

/// `latest.json` with one download under each of `keys`.
pub fn feed(version: &str, keys: &[String], url: &str, signature: &str) -> Vec<u8> {
    let platforms: serde_json::Map<String, serde_json::Value> = keys
        .iter()
        .map(|key| {
            (
                key.clone(),
                serde_json::json!({ "url": url, "signature": signature }),
            )
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "version": version,
        "notes": "What changed",
        "pub_date": "2026-12-01T00:00:00Z",
        "platforms": platforms,
    }))
    .unwrap()
}
