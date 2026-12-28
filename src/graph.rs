use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::types::DriveQuota;

const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";
const SMALL_UPLOAD_LIMIT: u64 = 4 * 1024 * 1024;
const UPLOAD_CHUNK_BYTES: usize = 16 * 327_680; // 5 MiB (320 KiB aligned)

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraphNodeRecord {
    pub id: String,
    pub parent_id: String,
    pub name: String,
    pub is_folder: bool,
    #[serde(default)]
    pub is_skipped_facet: bool,
}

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
    ResyncRequired,
    Http(String),
    Parse(String),
    Io(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GraphError::ResyncRequired => write!(f, "デルタトークン期限切れのため再同期が必要です"),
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

#[derive(Deserialize, Clone)]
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
    package: Option<serde_json::Value>,
    #[serde(rename = "remoteItem")]
    remote_item: Option<serde_json::Value>,
    deleted: Option<serde_json::Value>,
    root: Option<serde_json::Value>,
    #[serde(rename = "parentReference")]
    parent_ref: Option<ParentRefJson>,
    #[serde(rename = "@microsoft.graph.downloadUrl")]
    download_url: Option<String>,
}

#[derive(Deserialize, Clone)]
struct FileFacetJson {
    hashes: Option<HashesJson>,
}

#[derive(Deserialize, Clone)]
struct HashesJson {
    #[serde(rename = "quickXorHash")]
    quick_xor_hash: Option<String>,
}

#[derive(Deserialize, Clone)]
struct ParentRefJson {
    id: Option<String>,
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
    known_nodes: &mut BTreeMap<String, GraphNodeRecord>,
    root_id: &mut String,
) -> Result<(Vec<RemoteDeltaItem>, String), GraphError> {
    let mut url = delta_link
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}/me/drive/root/delta", GRAPH_BASE));

    let mut raw_items: Vec<DriveItemJson> = Vec::new();
    let mut final_delta = String::new();

    for _ in 0..500 {
        let resp = ureq::get(&url)
            .set("Authorization", &format!("Bearer {}", access_token))
            .timeout(Duration::from_secs(60))
            .call();

        let page: DeltaPage = parse_delta_response(resp)?;

        if let Some(batch) = page.value {
            raw_items.extend(batch);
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

    let missing_parents = ingest_nodes(&raw_items, known_nodes, root_id);
    for pid in missing_parents {
        if !pid.is_empty() && pid != *root_id && !known_nodes.contains_key(&pid) {
            let _ = fetch_and_cache_parent(access_token, &pid, known_nodes, root_id);
        }
    }

    let resolved = resolve_delta_items(&raw_items, known_nodes, root_id);
    Ok((resolved, final_delta))
}

fn ingest_nodes(
    raw_items: &[DriveItemJson],
    known_nodes: &mut BTreeMap<String, GraphNodeRecord>,
    root_id: &mut String,
) -> HashSet<String> {
    let mut need_parent_lookup = HashSet::new();

    for item in raw_items {
        if item.root.is_some() {
            *root_id = item.id.clone();
            continue;
        }

        let parent_id = item
            .parent_ref
            .as_ref()
            .and_then(|p| p.id.clone())
            .unwrap_or_default();
        let parent_path = item
            .parent_ref
            .as_ref()
            .and_then(|p| p.path.as_deref())
            .unwrap_or("");

        if root_id.is_empty() && !parent_id.is_empty() && is_root_parent_path(parent_path) {
            *root_id = parent_id.clone();
        }

        if item.deleted.is_some() {
            continue;
        }

        let is_skipped = item.package.is_some()
            || (item.remote_item.is_some() && item.file.is_none() && item.folder.is_none());
        let name = item.name.clone().unwrap_or_default();

        if !name.is_empty() {
            known_nodes.insert(
                item.id.clone(),
                GraphNodeRecord {
                    id: item.id.clone(),
                    parent_id: parent_id.clone(),
                    name,
                    is_folder: item.folder.is_some(),
                    is_skipped_facet: is_skipped,
                },
            );
        }

        if !parent_id.is_empty() && parent_path.is_empty() {
            need_parent_lookup.insert(parent_id);
        }
    }

    need_parent_lookup
}

fn fetch_and_cache_parent(
    access_token: &str,
    item_id: &str,
    known_nodes: &mut BTreeMap<String, GraphNodeRecord>,
    root_id: &mut String,
) -> Result<(), GraphError> {
    let mut cur_id = item_id.to_string();

    for _ in 0..16 {
        if cur_id.is_empty() || cur_id == *root_id || known_nodes.contains_key(&cur_id) {
            break;
        }

        let url = format!("{}/me/drive/items/{}", GRAPH_BASE, cur_id);
        let resp = ureq::get(&url)
            .set("Authorization", &format!("Bearer {}", access_token))
            .timeout(Duration::from_secs(20))
            .call();

        let item: DriveItemJson = parse_response(resp)?;
        if item.root.is_some() {
            *root_id = item.id;
            break;
        }

        let parent_id = item
            .parent_ref
            .as_ref()
            .and_then(|p| p.id.clone())
            .unwrap_or_default();
        let parent_path = item
            .parent_ref
            .as_ref()
            .and_then(|p| p.path.as_deref())
            .unwrap_or("");

        if root_id.is_empty() && !parent_id.is_empty() && is_root_parent_path(parent_path) {
            *root_id = parent_id.clone();
        }

        let is_skipped = item.package.is_some()
            || (item.remote_item.is_some() && item.file.is_none() && item.folder.is_none());

        known_nodes.insert(
            item.id.clone(),
            GraphNodeRecord {
                id: item.id,
                parent_id: parent_id.clone(),
                name: item.name.unwrap_or_default(),
                is_folder: item.folder.is_some(),
                is_skipped_facet: is_skipped,
            },
        );

        cur_id = parent_id;
    }

    Ok(())
}

fn resolve_delta_items(
    raw_items: &[DriveItemJson],
    known_nodes: &BTreeMap<String, GraphNodeRecord>,
    root_id: &str,
) -> Vec<RemoteDeltaItem> {
    let mut resolved = Vec::new();

    for item in raw_items {
        if item.root.is_some() {
            continue;
        }

        let is_deleted = item.deleted.is_some();
        let is_skipped = item.package.is_some()
            || (item.remote_item.is_some() && item.file.is_none() && item.folder.is_none());

        if !is_deleted && is_skipped {
            continue;
        }

        if !is_deleted && item.file.is_none() && item.folder.is_none() {
            continue;
        }

        let rel_path = match build_item_rel_path(item, known_nodes, root_id) {
            Some(p) => p,
            None => continue,
        };

        let name = item.name.clone().unwrap_or_else(|| {
            rel_path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string()
        });

        let qx_hash = item
            .file
            .as_ref()
            .and_then(|f| f.hashes.as_ref())
            .and_then(|h| h.quick_xor_hash.clone())
            .unwrap_or_default();

        resolved.push(RemoteDeltaItem {
            id: item.id.clone(),
            name,
            rel_path,
            is_folder: item.folder.is_some(),
            is_deleted,
            size: item.size.unwrap_or(0),
            e_tag: item.e_tag.clone().unwrap_or_default(),
            quick_xor_hash: qx_hash,
            last_modified: item.last_modified.clone().unwrap_or_default(),
        });
    }

    resolved.sort_by(|a, b| {
        a.is_deleted
            .cmp(&b.is_deleted)
            .then_with(|| b.is_folder.cmp(&a.is_folder))
            .then_with(|| a.rel_path.matches('/').count().cmp(&b.rel_path.matches('/').count()))
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });

    resolved
}

fn build_item_rel_path(
    item: &DriveItemJson,
    known_nodes: &BTreeMap<String, GraphNodeRecord>,
    root_id: &str,
) -> Option<String> {
    let parent_id = item
        .parent_ref
        .as_ref()
        .and_then(|p| p.id.as_deref())
        .unwrap_or("");
    let parent_path_raw = item
        .parent_ref
        .as_ref()
        .and_then(|p| p.path.as_deref())
        .unwrap_or("");

    if let Some(tree_path) = walk_parent_chain(item, parent_id, known_nodes, root_id) {
        return Some(tree_path);
    }

    let name = item.name.as_deref().unwrap_or("");
    let decoded_parent = strip_and_decode_root_prefix(parent_path_raw);

    if decoded_parent.is_empty() && name.is_empty() {
        return None;
    }

    if decoded_parent.is_empty() {
        return Some(name.to_string());
    }

    if name.is_empty() {
        return Some(decoded_parent);
    }

    Some(format!("{}/{}", decoded_parent, name))
}

fn walk_parent_chain(
    item: &DriveItemJson,
    parent_id: &str,
    known_nodes: &BTreeMap<String, GraphNodeRecord>,
    root_id: &str,
) -> Option<String> {
    let name = item.name.as_deref()?;
    if name.is_empty() || parent_id.is_empty() {
        return None;
    }

    if !root_id.is_empty() && parent_id == root_id {
        return Some(name.to_string());
    }

    let mut segments = vec![name.to_string()];
    let mut cur = parent_id;
    let mut visited = HashSet::new();

    for _ in 0..64 {
        if cur.is_empty() || (!root_id.is_empty() && cur == root_id) {
            segments.reverse();
            return Some(segments.join("/"));
        }

        if !visited.insert(cur.to_string()) {
            return None;
        }

        let node = known_nodes.get(cur)?;
        if node.is_skipped_facet {
            return None;
        }

        if !node.name.is_empty() {
            segments.push(node.name.clone());
        }

        cur = node.parent_id.as_str();
    }

    None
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

    let resp = open_download_stream(access_token, item_id)?;
    let total = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let tmp_path = temp_download_path(dest_path);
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

fn open_download_stream(access_token: &str, item_id: &str) -> Result<ureq::Response, GraphError> {
    let no_redirect = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(60))
        .build();

    let content_url = format!("{}/me/drive/items/{}/content", GRAPH_BASE, item_id);
    let first = no_redirect
        .get(&content_url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .call();

    match first {
        Ok(resp) if (301..=308).contains(&resp.status()) => {
            if let Some(loc) = resp.header("Location") {
                return ureq::get(loc)
                    .timeout(Duration::from_secs(300))
                    .call()
                    .map_err(map_ureq_err);
            }
        }
        Ok(resp) if resp.status() == 200 => return Ok(resp),
        Ok(_) => {}
        Err(_) => {}
    }

    let meta_url = format!("{}/me/drive/items/{}", GRAPH_BASE, item_id);
    let meta_resp = ureq::get(&meta_url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(30))
        .call();

    let item: DriveItemJson = parse_response(meta_resp)?;
    let dl_url = item.download_url.ok_or_else(|| {
        GraphError::Http("ダウンロードURL(@microsoft.graph.downloadUrl)を取得できませんでした".to_string())
    })?;

    ureq::get(&dl_url)
        .timeout(Duration::from_secs(300))
        .call()
        .map_err(map_ureq_err)
}

fn temp_download_path(dest_path: &Path) -> PathBuf {
    let name = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    dest_path.with_file_name(format!("{}.kanoayu_dl.part", name))
}

pub fn upload_item(
    access_token: &str,
    rel_path: &str,
    local_path: &Path,
    folder_cache: &mut HashSet<String>,
    on_progress: impl FnMut(u64, u64),
) -> Result<UploadedItemMeta, GraphError> {
    ensure_remote_folders(access_token, rel_path, folder_cache)?;

    let meta = fs::metadata(local_path).map_err(|e| GraphError::Io(e.to_string()))?;
    let total = meta.len();

    if total <= SMALL_UPLOAD_LIMIT {
        return upload_small_file(access_token, rel_path, local_path, total, on_progress);
    }

    upload_large_chunked(access_token, rel_path, local_path, total, on_progress)
}

pub fn ensure_remote_folders(
    access_token: &str,
    rel_path: &str,
    verified_cache: &mut HashSet<String>,
) -> Result<(), GraphError> {
    let norm = rel_path.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();

    if parts.len() <= 1 {
        return Ok(());
    }

    let dir_parts = &parts[..parts.len() - 1];
    let mut built = String::new();

    for &seg in dir_parts {
        let parent = built.clone();
        if !built.is_empty() {
            built.push('/');
        }
        built.push_str(seg);

        if verified_cache.contains(&built) {
            continue;
        }

        create_single_remote_folder(access_token, &parent, seg)?;
        verified_cache.insert(built.clone());
    }

    Ok(())
}

fn create_single_remote_folder(
    access_token: &str,
    parent_rel: &str,
    folder_name: &str,
) -> Result<(), GraphError> {
    let url = if parent_rel.is_empty() {
        format!("{}/me/drive/root/children", GRAPH_BASE)
    } else {
        format!(
            "{}/me/drive/root:/{}:/children",
            GRAPH_BASE,
            encode_graph_path(parent_rel)
        )
    };

    let body = serde_json::json!({
        "name": folder_name,
        "folder": {},
        "@microsoft.graph.conflictBehavior": "fail"
    });

    let resp = ureq::post(&url)
        .set("Authorization", &format!("Bearer {}", access_token))
        .timeout(Duration::from_secs(30))
        .send_json(body);

    match resp {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(409, _)) => Ok(()),
        Err(e) => Err(map_ureq_err(e)),
    }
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
    let url = format!(
        "{}/me/drive/root:/{}:/content?@microsoft.graph.conflictBehavior=replace",
        GRAPH_BASE, encoded
    );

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

    Err(GraphError::Parse(
        "チャンクアップロード完了応答を受信できませんでした".to_string(),
    ))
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

fn is_root_parent_path(raw: &str) -> bool {
    let t = raw.trim().trim_end_matches('/');
    t.ends_with("root:")
}

fn strip_and_decode_root_prefix(raw: &str) -> String {
    let tail = match raw.split_once("root:") {
        Some((_, after)) => after.trim_start_matches('/'),
        None => raw.trim_start_matches('/'),
    };

    if tail.is_empty() {
        return String::new();
    }

    tail.split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| urlencoding::decode(seg).unwrap_or_else(|_| seg.into()).into_owned())
        .collect::<Vec<_>>()
        .join("/")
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

fn parse_delta_response<T: for<'de> Deserialize<'de>>(
    resp: Result<ureq::Response, ureq::Error>,
) -> Result<T, GraphError> {
    match resp {
        Ok(ok) => ok.into_json().map_err(|e| GraphError::Parse(e.to_string())),
        Err(ureq::Error::Status(410, _)) => Err(GraphError::ResyncRequired),
        Err(ureq::Error::Status(code, err_resp)) => {
            let text = err_resp.into_string().unwrap_or_default();
            if text.contains("resyncRequired") {
                return Err(GraphError::ResyncRequired);
            }
            Err(GraphError::Http(format!("HTTP {}: {}", code, text)))
        }
        Err(e) => Err(GraphError::Http(e.to_string())),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_reconstructs_path_from_parent_ids_without_path_field() {
        let json = r#"{
            "value": [
                { "id": "ROOT1", "name": "root", "root": {}, "folder": {} },
                { "id": "DIR1", "name": "ドキュメント", "folder": {}, "parentReference": { "id": "ROOT1" } },
                { "id": "DIR2", "name": "仕事", "folder": {}, "parentReference": { "id": "DIR1" } },
                { "id": "FILE1", "name": "議事録.txt", "size": 42, "file": {}, "parentReference": { "id": "DIR2" } },
                { "id": "PKG1", "name": "MyNotebook", "package": { "type": "oneNote" }, "parentReference": { "id": "ROOT1" } }
            ]
        }"#;

        let page: DeltaPage = serde_json::from_str(json).unwrap();
        let raw = page.value.unwrap();
        let mut nodes = BTreeMap::new();
        let mut root_id = String::new();

        ingest_nodes(&raw, &mut nodes, &mut root_id);
        assert_eq!(root_id, "ROOT1");

        let resolved = resolve_delta_items(&raw, &nodes, &root_id);
        assert_eq!(resolved.len(), 3);
        assert_eq!(resolved[0].rel_path, "ドキュメント");
        assert!(resolved[0].is_folder);
        assert_eq!(resolved[1].rel_path, "ドキュメント/仕事");
        assert!(resolved[1].is_folder);
        assert_eq!(resolved[2].rel_path, "ドキュメント/仕事/議事録.txt");
        assert!(!resolved[2].is_folder);
    }

    #[test]
    fn decodes_percent_encoded_japanese_parent_path() {
        let decoded = strip_and_decode_root_prefix(
            "/drives/12345/root:/%E3%83%89%E3%82%AD%E3%83%A5%E3%83%A1%E3%83%B3%E3%83%88/My%20Docs",
        );
        assert_eq!(decoded, "ドキュメント/My Docs");
    }
}
