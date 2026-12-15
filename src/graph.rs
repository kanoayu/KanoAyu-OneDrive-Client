use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use crate::types::DriveQuota;

const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";
const SMALL_UPLOAD_LIMIT: u64 = 4 * 1024 * 1024;
const UPLOAD_CHUNK_BYTES: usize = 16 * 327_680; // 5 MiB (320 KiB aligned)

#[derive(Debug, Clone)]
pub struct RemoteDeltaItem {
    pub id: String,
    pub name: String,
    pub rel_path: String,
    pub is_folder: bool,
    pub is_deleted: bool,
    pub size: u64,
    pub e_tag: String,
    pub quick_xor_hash: String,
    pub last_modified: String,
}

#[derive(Debug, Clone)]
pub struct UploadedItemMeta {
    pub id: String,
    pub size: u64,
    pub e_tag: String,
    pub quick_xor_hash: String,
    pub last_modified: String,
}

#[derive(Debug)]
pub enum GraphError {
    Http(String),
    Parse(String),
    Io(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GraphError::Http(s) => write!(f, "Graph API 通信エラー: {}", s),
            GraphError::Parse(s) => write!(f, "Graph API 解析エラー: {}", s),
            GraphError::Io(s) => write!(f, "ファイル操作エラー: {}", s),
        }
    }
}

#[derive(Deserialize)]
struct DriveResponse {
    owner: Option<DriveOwner>,
    quota: Option<DriveQuotaJson>,
}

#[derive(Deserialize)]
struct DriveOwner {
    user: Option<DriveUser>,
}

#[derive(Deserialize)]
struct DriveUser {
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
struct DriveQuotaJson {
    used: Option<u64>,
    total: Option<u64>,
}

#[derive(Deserialize)]
struct DeltaPage {
    value: Option<Vec<DriveItemJson>>,
    #[serde(rename = "@odata.nextLink")]
    next_link: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    delta_link: Option<String>,
}

#[derive(Deserialize)]
struct DriveItemJson {
    id: String,
    name: Option<String>,
    size: Option<u64>,
    #[serde(rename = "eTag")]
    e_tag: Option<String>,
    #[serde(rename = "lastModifiedDateTime")]
    last_modified: Option<String>,
    folder: Option<serde_json::Value>,
    file: Option<FileFacetJson>,
    deleted: Option<serde_json::Value>,
    root: Option<serde_json::Value>,
    #[serde(rename = "parentReference")]
    parent_ref: Option<ParentRefJson>,
}

#[derive(Deserialize)]
struct FileFacetJson {
    hashes: Option<HashesJson>,
}

#[derive(Deserialize)]
struct HashesJson {
    #[serde(rename = "quickXorHash")]
    quick_xor_hash: Option<String>,
}

#[derive(Deserialize)]
struct ParentRefJson {
    path: Option<String>,
}

#[derive(Deserialize)]
struct UploadSessionResponse {
    #[serde(rename = "uploadUrl")]
    upload_url: String,
}

pub fn get_drive_info(access_token: &str) -> Result<DriveQuota, GraphError> {
    let url = format!("{}/me/drive", GRAPH_BASE);
    let resp = ureq::get(&url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(30))
        .call();

    let data: DriveResponse = parse_response(resp)?;
    let owner_name = data
        .owner
        .and_then(|o| o.user)
        .map(|u| {
            u.display_name
                .or(u.email)
                .unwrap_or_else(|| "Microsoft アカウント".to_string())
        })
        .unwrap_or_else(|| "Microsoft アカウント".to_string());

    let (used_bytes, total_bytes) = match data.quota {
        Some(q) => (q.used.unwrap_or(0), q.total.unwrap_or(0)),
        None => (0, 0),
    };

    Ok(DriveQuota {
        owner_name,
        used_bytes,
        total_bytes,
    })
}

pub fn fetch_delta(
    access_token: &str,
    delta_link: Option<&str>,
) -> Result<(Vec<RemoteDeltaItem>, String), GraphError> {
    let mut url = delta_link
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}/me/drive/root/delta", GRAPH_BASE));

    let mut items = Vec::new();
    let mut final_delta = String::new();

    for _ in 0..500 {
        let resp = ureq::get(&url)
            .set("Authorization", &format!("Bearer {}", access_token))
            .timeout(Duration::from_secs(60))
            .call();

        let page: DeltaPage = parse_response(resp)?;

        if let Some(raw_items) = page.value {
            for item in raw_items {
                if item.root.is_some() {
                    continue;
                }

                if let Some(converted) = convert_delta_item(item) {
                    items.push(converted);
                }
            }
        }

        if let Some(next) = page.next_link {
            url = next;
            continue;
        }

        if let Some(delta) = page.delta_link {
            final_delta = delta;
        }

        break;
    }

    Ok((items, final_delta))
}

pub fn download_item(
    access_token: &str,
    item_id: &str,
    dest_path: &Path,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), GraphError> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| GraphError::Io(e.to_string()))?;
    }

    let url = format!("{}/me/drive/items/{}/content", GRAPH_BASE, item_id);
    let resp = ureq::get(&url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(300))
        .call()
        .map_err(map_ureq_err)?;

    let total = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let tmp_path = dest_path.with_extension("kanoayu_dl.part");
    let mut reader = resp.into_reader();
    let mut out = File::create(&tmp_path).map_err(|e| GraphError::Io(e.to_string()))?;
    let mut buf = [0u8; 65536];
    let mut written = 0u64;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| GraphError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }

        out.write_all(&buf[..n])
            .map_err(|e| GraphError::Io(e.to_string()))?;
        written = written.saturating_add(n as u64);
        on_progress(written, total);
    }

    out.flush().map_err(|e| GraphError::Io(e.to_string()))?;
    drop(out);

    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }

    fs::rename(&tmp_path, dest_path).map_err(|e| GraphError::Io(e.to_string()))
}

pub fn upload_item(
    access_token: &str,
    rel_path: &str,
    local_path: &Path,
    on_progress: impl FnMut(u64, u64),
) -> Result<UploadedItemMeta, GraphError> {
    let meta = fs::metadata(local_path).map_err(|e| GraphError::Io(e.to_string()))?;
    let total = meta.len();

    if total <= SMALL_UPLOAD_LIMIT {
        return upload_small_file(access_token, rel_path, local_path, total, on_progress);
    }

    upload_large_chunked(access_token, rel_path, local_path, total, on_progress)
}

#[allow(dead_code)]
pub fn delete_item(access_token: &str, item_id: &str) -> Result<(), GraphError> {
    let url = format!("{}/me/drive/items/{}", GRAPH_BASE, item_id);
    let resp = ureq::delete(&url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(30))
        .call();

    match resp {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(404, _)) => Ok(()),
        Err(e) => Err(map_ureq_err(e)),
    }
}

fn upload_small_file(
    access_token: &str,
    rel_path: &str,
    local_path: &Path,
    total: u64,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<UploadedItemMeta, GraphError> {
    let bytes = fs::read(local_path).map_err(|e| GraphError::Io(e.to_string()))?;
    let encoded = encode_graph_path(rel_path);
    let url = format!("{}/me/drive/root:/{}:/content", GRAPH_BASE, encoded);

    let resp = ureq::put(&url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .set("Content-Type", "application/octet-stream")
        .timeout(Duration::from_secs(120))
        .send_bytes(&bytes);

    let item: DriveItemJson = parse_response(resp)?;
    on_progress(total, total);
    Ok(meta_from_item(item))
}

fn upload_large_chunked(
    access_token: &str,
    rel_path: &str,
    local_path: &Path,
    total: u64,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<UploadedItemMeta, GraphError> {
    let encoded = encode_graph_path(rel_path);
    let session_url = format!(
        "{}/me/drive/root:/{}:/createUploadSession",
        GRAPH_BASE, encoded
    );

    let body = serde_json::json!({
        "item": {
            "@microsoft.graph.conflictBehavior": "replace"
        }
    });

    let sess_resp = ureq::post(&session_url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(30))
        .send_json(body);

    let session: UploadSessionResponse = parse_response(sess_resp)?;
    let mut file = File::open(local_path).map_err(|e| GraphError::Io(e.to_string()))?;
    let mut offset = 0u64;
    let mut chunk_buf = vec![0u8; UPLOAD_CHUNK_BYTES];

    while offset < total {
        let to_read = ((total - offset) as usize).min(UPLOAD_CHUNK_BYTES);
        let slice = &mut chunk_buf[..to_read];
        file.read_exact(slice)
            .map_err(|e| GraphError::Io(e.to_string()))?;

        let end = offset + (to_read as u64) - 1;
        let range = format!("bytes {}-{}/{}", offset, end, total);

        let put_resp = ureq::put(&session.upload_url)
            .set("Content-Range", &range)
            .set("Content-Type", "application/octet-stream")
            .timeout(Duration::from_secs(180))
            .send_bytes(slice)
            .map_err(map_ureq_err)?;

        let status = put_resp.status();
        offset += to_read as u64;
        on_progress(offset, total);

        if status == 200 || status == 201 {
            let item: DriveItemJson = put_resp
                .into_json()
                .map_err(|e| GraphError::Parse(e.to_string()))?;
            return Ok(meta_from_item(item));
        }
    }

    Err(GraphError::Parse("チャンクアップロード完了応答を受信できませんでした".to_string()))
}

fn convert_delta_item(item: DriveItemJson) -> Option<RemoteDeltaItem> {
    let name = item.name.unwrap_or_default();
    let is_deleted = item.deleted.is_some();

    if name.is_empty() && !is_deleted {
        return None;
    }

    let parent_rel = item
        .parent_ref
        .and_then(|p| p.path)
        .map(|p| strip_drive_root_prefix(&p))
        .unwrap_or_default();

    let rel_path = if parent_rel.is_empty() {
        name.clone()
    } else if name.is_empty() {
        parent_rel
    } else {
        format!("{}/{}", parent_rel, name)
    };

    let qx_hash = item
        .file
        .and_then(|f| f.hashes)
        .and_then(|h| h.quick_xor_hash)
        .unwrap_or_default();

    Some(RemoteDeltaItem {
        id: item.id,
        name,
        rel_path,
        is_folder: item.folder.is_some(),
        is_deleted,
        size: item.size.unwrap_or(0),
        e_tag: item.e_tag.unwrap_or_default(),
        quick_xor_hash: qx_hash,
        last_modified: item.last_modified.unwrap_or_default(),
    })
}

fn meta_from_item(item: DriveItemJson) -> UploadedItemMeta {
    let qx_hash = item
        .file
        .and_then(|f| f.hashes)
        .and_then(|h| h.quick_xor_hash)
        .unwrap_or_default();

    UploadedItemMeta {
        id: item.id,
        size: item.size.unwrap_or(0),
        e_tag: item.e_tag.unwrap_or_default(),
        quick_xor_hash: qx_hash,
        last_modified: item.last_modified.unwrap_or_default(),
    }
}

fn strip_drive_root_prefix(raw: &str) -> String {
    if let Some((_, tail)) = raw.split_once("root:") {
        return tail.trim_start_matches('/').to_string();
    }

    raw.trim_start_matches('/').to_string()
}

fn encode_graph_path(rel_path: &str) -> String {
    rel_path
        .replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn parse_response<T: for<'de> Deserialize<'de>>(
    resp: Result<ureq::Response, ureq::Error>,
) -> Result<T, GraphError> {
    match resp {
        Ok(ok) => ok.into_json().map_err(|e| GraphError::Parse(e.to_string())),
        Err(e) => Err(map_ureq_err(e)),
    }
}

fn map_ureq_err(err: ureq::Error) -> GraphError {
    match err {
        ureq::Error::Status(code, resp) => {
            let text = resp.into_string().unwrap_or_default();
            GraphError::Http(format!("HTTP {}: {}", code, text))
        }
        other => GraphError::Http(other.to_string()),
    }
}
