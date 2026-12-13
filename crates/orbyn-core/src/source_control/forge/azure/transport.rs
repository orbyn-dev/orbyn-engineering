//! The CLI owns credentials. Only the normalized cloud URL and validated path
//! segments leave this module. No URL from a response is used as an API target.
use super::{CoreError, Forge, Path, Result, Value, field, invalid};
use crate::source_control::forge::call;
use crate::source_control::git::{git, text};
use std::path::PathBuf;

type Scope = (String, String, String);

fn bad_origin() -> CoreError {
    CoreError::Invalid(
        "Expected an Azure DevOps Services origin with organization, project and repository."
            .into(),
    )
}

fn segment(raw: &str) -> Option<String> {
    let mut decoded = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            if !digits.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
        } else {
            b
        });
    }
    let name = String::from_utf8(decoded).ok()?;
    (!name.is_empty()
        && name.len() <= 256
        && name.trim() == name
        && !name.starts_with(['.', '-'])
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '(' | ')')))
    .then_some(name)
}

pub(in crate::source_control::forge) fn origin(url: &str) -> Option<Scope> {
    let url = url.trim_end_matches('/');
    if url.chars().any(char::is_control) || url.contains(['?', '#', '\\']) {
        return None;
    }
    let (host, path, ssh) = if let Some(rest) = url.strip_prefix("https://") {
        let (auth, path) = rest.split_once('/')?;
        let host = if let Some((user, host)) = auth.split_once('@') {
            segment(user)?;
            host
        } else {
            auth
        };
        (host.strip_suffix(":443").unwrap_or(host), path, false)
    } else if let Some(rest) = url.strip_prefix("ssh://git@") {
        let (host, path) = rest.split_once('/')?;
        (host.strip_suffix(":22").unwrap_or(host), path, true)
    } else {
        let (host, path) = url.strip_prefix("git@")?.split_once(':')?;
        (host, path, true)
    };
    let host = host.to_ascii_lowercase();
    let parts = path.split('/').collect::<Vec<_>>();
    let (org, project, repo) = match (host.as_str(), ssh, parts.as_slice()) {
        ("dev.azure.com", false, [org, project, "_git", repo]) => (*org, *project, *repo),
        ("ssh.dev.azure.com", true, ["v3", org, project, repo]) => (*org, *project, *repo),
        (domain, false, [project, "_git", repo])
        | (domain, false, ["DefaultCollection", project, "_git", repo]) => {
            (domain.strip_suffix(".visualstudio.com")?, *project, *repo)
        }
        _ => return None,
    };
    if org.is_empty()
        || org.len() > 50
        || org.starts_with('-')
        || org.ends_with('-')
        || !org.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    Some((
        format!("https://dev.azure.com/{org}"),
        segment(project)?,
        segment(repo.strip_suffix(".git").unwrap_or(repo))?,
    ))
}

pub(in crate::source_control::forge) fn guid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub(in crate::source_control::forge) struct Target {
    pub(in crate::source_control::forge) organization: String,
    pub(in crate::source_control::forge) project: String,
    pub(in crate::source_control::forge) repository: String,
    pub(super) project_name: String,
    browser_repo: String,
}

// az devops invoke accepts JSON only via --in-file. Never put a body in argv.
// A fresh private directory keeps both file creation and cancellation cleanup
// scoped to precisely this request.
struct Body(PathBuf);
impl Drop for Body {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("request.json"));
        let _ = std::fs::remove_dir(&self.0);
    }
}
impl Body {
    fn create(value: &Value) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("orbyn-azure-{}", crate::util::new_id()));
        let mut dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&path)?;
        let guard = Self(path);
        crate::util::write_private(&guard.0.join("request.json"), &serde_json::to_vec(value)?)?;
        Ok(guard)
    }
}

async fn json(cwd: &Path, args: &[&str]) -> Result<Value> {
    let output = call(Forge::Azure, cwd, args).await?;
    if output.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&output).map_err(|_| invalid("JSON response"))
}

impl Target {
    /// Resolve a repository by name once, then address every resource by GUID.
    pub(in crate::source_control::forge) async fn resolve(cwd: &Path) -> Result<Self> {
        let url = git(cwd, &["remote", "get-url", "origin"])
            .await
            .map_err(|_| bad_origin())?;
        Self::resolve_remote(cwd, &text(&url)).await
    }

    pub(in crate::source_control::forge) async fn resolve_remote(
        cwd: &Path,
        remote: &str,
    ) -> Result<Self> {
        let (organization, project, repository) = origin(remote).ok_or_else(bad_origin)?;
        let mut target = Self {
            organization,
            project,
            repository,
            project_name: String::new(),
            browser_repo: String::new(),
        };
        let row = target.get(cwd, "repositories", &[], &[]).await?;
        let project_id = field(&row["project"], "id");
        let repo_id = field(&row, "id");
        let matches = |name: &str, entity: &Value| {
            name.eq_ignore_ascii_case(field(entity, "name"))
                || name.eq_ignore_ascii_case(field(entity, "id"))
        };
        if !guid(project_id)
            || !guid(repo_id)
            || !matches(&target.project, &row["project"])
            || !matches(&target.repository, &row)
        {
            return Err(invalid("repository identity"));
        }
        // Build the same browser route as az repos pr show --open. Names
        // from the service are validated again before constructing a URL.
        let project_name = segment(field(&row["project"], "name")).ok_or_else(bad_origin)?;
        let repo_name = segment(field(&row, "name")).ok_or_else(bad_origin)?;
        let mut browser = reqwest::Url::parse(&target.organization).map_err(|_| bad_origin())?;
        browser
            .path_segments_mut()
            .map_err(|_| bad_origin())?
            .extend([project_name.as_str(), "_git", repo_name.as_str()]);
        target.browser_repo = browser.into();
        target.project_name = project_name;
        target.project = project_id.into();
        target.repository = repo_id.into();
        Ok(target)
    }

    pub(in crate::source_control::forge) fn pull_url(&self, number: u64) -> String {
        format!("{}/pullrequest/{number}", self.browser_repo)
    }

    pub(in crate::source_control::forge) async fn pr_command(
        &self,
        cwd: &Path,
        command: &str,
        args: &[&str],
    ) -> Result<Value> {
        self.command(cwd, &["repos", "pr", command], args).await
    }

    pub(super) async fn command(
        &self,
        cwd: &Path,
        command: &[&str],
        args: &[&str],
    ) -> Result<Value> {
        let mut params = command.to_vec();
        params.extend([
            "--organization",
            &self.organization,
            "--detect",
            "false",
            "--output",
            "json",
        ]);
        params.extend_from_slice(args);
        json(cwd, &params).await
    }

    pub(in crate::source_control::forge) async fn get(
        &self,
        cwd: &Path,
        resource: &str,
        route: &[String],
        query: &[String],
    ) -> Result<Value> {
        self.invoke(cwd, resource, route, query, "GET", None).await
    }

    pub(in crate::source_control::forge) async fn send(
        &self,
        cwd: &Path,
        method: &str,
        resource: &str,
        route: &[String],
        body: Option<&Value>,
    ) -> Result<Value> {
        self.invoke(cwd, resource, route, &[], method, body).await
    }

    async fn invoke(
        &self,
        cwd: &Path,
        resource: &str,
        route: &[String],
        query: &[String],
        method: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        // The extension parses the version as a float after stripping "-preview".
        // It cannot accept a fourth component like 7.1-preview.1.
        let (area, version) = match resource {
            "evaluations" => ("policy", "7.1-preview"),
            "builds" => ("build", "7.1"),
            _ => ("git", "7.1"),
        };
        let mut args = vec![
            "devops",
            "invoke",
            "--area",
            area,
            "--resource",
            resource,
            "--organization",
            &self.organization,
            "--detect",
            "false",
            "--api-version",
            version,
            "--http-method",
            method,
            "--output",
            "json",
        ];
        let project = format!("project={}", self.project);
        let repository = format!("repositoryId={}", self.repository);
        args.extend(["--route-parameters", project.as_str()]);
        if area == "git" {
            args.push(&repository);
        }
        args.extend(route.iter().map(String::as_str));
        if !query.is_empty() {
            args.push("--query-parameters");
            args.extend(query.iter().map(String::as_str));
        }
        let guard = body.map(Body::create).transpose()?;
        let path = guard.as_ref().map(|d| d.0.join("request.json"));
        if let Some(path) = &path {
            args.extend([
                "--in-file",
                path.to_str().ok_or_else(|| {
                    CoreError::Invalid("Azure needs a UTF-8 temporary directory.".into())
                })?,
            ]);
        }
        json(cwd, &args).await
    }
}
