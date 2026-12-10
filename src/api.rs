use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT_LANGUAGE, HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

const BASE_URL: &str = "https://www.wenshushu.cn";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    PickupCode(String),
    TaskId(String),
    ShareToken(String),
}

pub fn parse_target(input: &str) -> Result<Target> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("pickup code or link cannot be empty");
    }

    // Handle full URLs like https://www.wenshushu.cn/f/<tid> or /t/<token>
    if let Some(idx) = trimmed.find("/f/") {
        let rest = &trimmed[idx + 3..];
        let tid = rest
            .split(|c: char| c == '?' || c == '#' || c == '/' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if !tid.is_empty() {
            return Ok(Target::TaskId(tid.to_string()));
        }
    }

    if let Some(idx) = trimmed.find("/t/") {
        let rest = &trimmed[idx + 3..];
        let token = rest
            .split(|c: char| c == '?' || c == '#' || c == '/' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if !token.is_empty() {
            return Ok(Target::ShareToken(token.to_string()));
        }
    }

    if trimmed.len() == 5 && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(Target::PickupCode(trimmed.to_string()));
    }

    if trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Ok(Target::TaskId(trimmed.to_string()));
    }

    bail!("unrecognized pickup code or link: {trimmed}");
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "unnamed".to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Deserialize)]
struct ApiResponse<T> {
    code: i64,
    #[serde(default)]
    message: String,
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct LoginData {
    token: String,
}

#[derive(Debug, Deserialize)]
struct UseCodeData {
    tid: String,
    #[serde(default)]
    task_type: String,
}

#[derive(Debug, Deserialize)]
pub struct TaskInfo {
    pub boxid: String,
    pub ufileid: String,
    #[serde(default)]
    pub need_pwd: bool,
    #[serde(default, rename = "notDownload")]
    pub not_download: bool,
    #[serde(default)]
    pub remark: String,
}

#[derive(Debug, Deserialize)]
struct FileListData {
    #[serde(default, rename = "fileList")]
    file_list: Vec<RemoteEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteEntry {
    pub fid: String,
    #[serde(rename = "type")]
    pub entry_type: i32,
    pub fname: String,
    #[serde(default)]
    pub size: String,
}

#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub fid: String,
    pub relative_path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
struct SignData {
    #[serde(default)]
    url: String,
}

pub struct WssClient {
    http: reqwest::Client,
    token: Option<String>,
}

impl WssClient {
    pub fn new() -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert("Prod", HeaderValue::from_static("com.wenshushu.web.pc"));
        headers.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_static("zh-CN, en-um;q=0.9"),
        );
        headers.insert(ORIGIN, HeaderValue::from_static(BASE_URL));
        headers.insert(
            REFERER,
            HeaderValue::from_static("https://www.wenshushu.cn/"),
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36",
            ),
        );

        let http = reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .context("failed to build HTTP client")?;

        Ok(Self { http, token: None })
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    async fn post_api<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<ApiResponse<T>> {
        let url = format!("{BASE_URL}{path}");
        let mut req = self.http.post(&url).json(body);
        if let Some(token) = &self.token {
            req = req.header("X-TOKEN", token);
        }

        let resp = req
            .send()
            .await
            .with_context(|| format!("request to {path} failed"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .with_context(|| format!("failed to read response from {path}"))?;

        if !status.is_success() {
            bail!("request to {path} returned HTTP {status}: {text}");
        }

        serde_json::from_str(&text)
            .with_context(|| format!("failed to parse JSON from {path}: {text}"))
    }

    pub async fn login_anonymous(&mut self) -> Result<()> {
        let resp: ApiResponse<LoginData> = self
            .post_api("/ap/login/anonymous", &json!({ "dev_info": "{}" }))
            .await?;

        if resp.code != 0 {
            bail!(
                "anonymous login failed (code={}): {}",
                resp.code,
                resp.message
            );
        }
        let data = resp.data.context("missing data in login response")?;
        self.token = Some(data.token);
        Ok(())
    }

    pub async fn resolve_tid(&self, target: &Target) -> Result<String> {
        match target {
            Target::TaskId(tid) => Ok(tid.clone()),
            Target::PickupCode(code) => {
                let resp: ApiResponse<UseCodeData> = self
                    .post_api("/ap/task/use_code", &json!({ "code": code }))
                    .await?;
                if resp.code != 0 {
                    if resp.code == 1010 || resp.message == "TR_A_PCFICR" {
                        bail!("pickup code \"{code}\" is invalid or expired");
                    }
                    bail!(
                        "failed to resolve pickup code \"{code}\" (code={}): {}",
                        resp.code,
                        resp.message
                    );
                }
                let data = resp.data.context("missing data in use_code response")?;
                if data.task_type == "collect" {
                    bail!("pickup code \"{code}\" belongs to a file-collection task, not a downloadable share");
                }
                Ok(data.tid)
            }
            Target::ShareToken(token) => {
                let resp: ApiResponse<UseCodeData> = self
                    .post_api("/ap/task/token", &json!({ "token": token }))
                    .await?;
                if resp.code != 0 {
                    bail!(
                        "failed to resolve share token (code={}): {}",
                        resp.code,
                        resp.message
                    );
                }
                let data = resp.data.context("missing data in task/token response")?;
                Ok(data.tid)
            }
        }
    }

    pub async fn get_task_info(&self, tid: &str, password: &str) -> Result<TaskInfo> {
        let resp: ApiResponse<TaskInfo> = self
            .post_api(
                "/ap/task/mgrtask",
                &json!({ "tid": tid, "password": password }),
            )
            .await?;

        if resp.code != 0 {
            if resp.code == 1088 || resp.message == "TR_E_TASKNEXT" {
                bail!("share task \"{tid}\" does not exist or has expired");
            }
            bail!(
                "failed to fetch task info (code={}): {}",
                resp.code,
                resp.message
            );
        }

        let info = resp.data.context("missing data in mgrtask response")?;
        if info.need_pwd && password.is_empty() {
            bail!("this share is password-protected; pass `-p <password>`");
        }
        if info.not_download {
            bail!("downloads are disabled for this share");
        }
        Ok(info)
    }

    async fn list_dir(&self, bid: &str, pid: &str) -> Result<Vec<RemoteEntry>> {
        let mut all = Vec::new();
        let mut start: usize = 0;
        let page_size: usize = 50;

        loop {
            let resp: ApiResponse<FileListData> = self
                .post_api(
                    "/ap/ufile/nlist",
                    &json!({
                        "start": start,
                        "sort": { "name": "asc" },
                        "bid": bid,
                        "pid": pid,
                        "options": { "uploader": "true" },
                        "size": page_size,
                    }),
                )
                .await?;

            if resp.code != 0 {
                bail!(
                    "failed to list files (code={}): {}",
                    resp.code,
                    resp.message
                );
            }

            let batch = resp.data.map(|d| d.file_list).unwrap_or_default();
            let count = batch.len();
            all.extend(batch);

            if count < page_size {
                break;
            }
            start += count;
        }

        Ok(all)
    }

    pub async fn collect_files(&self, bid: &str, root_pid: &str) -> Result<Vec<DownloadItem>> {
        let mut items = Vec::new();
        let mut queue = vec![(root_pid.to_string(), PathBuf::new())];

        while let Some((pid, prefix)) = queue.pop() {
            let entries = self.list_dir(bid, &pid).await?;
            for entry in entries {
                let safe_name = sanitize_filename(&entry.fname);
                let rel_path = prefix.join(safe_name);
                if entry.entry_type == 2 {
                    // Directory
                    queue.push((entry.fid, rel_path));
                } else {
                    let size = entry.size.parse::<u64>().unwrap_or(0);
                    items.push(DownloadItem {
                        fid: entry.fid,
                        relative_path: rel_path,
                        size,
                    });
                }
            }
        }

        Ok(items)
    }

    pub async fn get_download_url(&self, fid: &str) -> Result<String> {
        let resp: ApiResponse<SignData> = self
            .post_api(
                "/ap/dl/sign",
                &json!({
                    "ufileid": fid,
                    "type": 1,
                }),
            )
            .await?;

        if resp.code != 0 {
            if resp.code == 1033 {
                bail!("this file requires a logged-in wenshushu account to download (code=1033)");
            }
            bail!(
                "failed to get download URL (code={}): {}",
                resp.code,
                resp.message
            );
        }

        let data = resp.data.context("missing data in dl/sign response")?;
        if data.url.is_empty() {
            bail!("server did not return a download URL (login or download limit may apply)");
        }
        Ok(data.url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_target() {
        assert_eq!(
            parse_target("ppn6t").unwrap(),
            Target::PickupCode("ppn6t".to_string())
        );
        assert_eq!(
            parse_target("  rnxmb ").unwrap(),
            Target::PickupCode("rnxmb".to_string())
        );
        assert_eq!(
            parse_target("https://www.wenshushu.cn/f/d93veb8ag39").unwrap(),
            Target::TaskId("d93veb8ag39".to_string())
        );
        assert_eq!(
            parse_target("https://www.wenshushu.cn/t/HMcOWIjcdqWGvgTs").unwrap(),
            Target::ShareToken("HMcOWIjcdqWGvgTs".to_string())
        );
        assert_eq!(
            parse_target("d93veb8ag39").unwrap(),
            Target::TaskId("d93veb8ag39".to_string())
        );
    }

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("a/b\\c.txt"), "a_b_c.txt");
        assert_eq!(sanitize_filename(".."), "unnamed");
        assert_eq!(sanitize_filename("sample.txt"), "sample.txt");
    }
}
