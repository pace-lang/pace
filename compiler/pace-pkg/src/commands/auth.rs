use super::registry_base_url;
use crate::pace_home_dir;
use serde::Deserialize;
use std::env;
use std::fs;
use toml_edit::DocumentMut;

#[derive(Debug, Deserialize)]
struct VerifyResponse {
    name: String,
    email: Option<String>,
    scopes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubOidcTokenResponse {
    value: String,
}


fn save_credentials(token: &str) -> Result<std::path::PathBuf, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Authentication token cannot be empty".to_string());
    }
    let pace_dir = pace_home_dir()?;
    if !pace_dir.exists() {
        fs::create_dir_all(&pace_dir)
            .map_err(|e| format!("Failed to create .pace dir: {}", e))?;
    }
    let creds_path = pace_dir.join("credentials.toml");
    let content = format!("token = \"{}\"\n", trimmed.replace('"', "\\\""));

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&creds_path)
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
        f.write_all(content.as_bytes())
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&creds_path, content)
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
    }

    Ok(creds_path)
}

fn resolve_auth_token_with_source() -> Result<(String, String), String> {
    if let Ok(env_token) = env::var("PACE_TOKEN") {
        let trimmed = env_token.trim().to_string();
        if !trimmed.is_empty() {
            return Ok((trimmed, "PACE_TOKEN".to_string()));
        }
    }

    if let Ok(pace_dir) = pace_home_dir() {
        let creds_path = pace_dir.join("credentials.toml");
        if creds_path.exists()
            && let Ok(content) = fs::read_to_string(&creds_path)
            && let Ok(doc) = content.parse::<DocumentMut>()
            && let Some(tok) = doc
                .get("token")
                .and_then(|t| t.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        {
            return Ok((tok, creds_path.display().to_string()));
        }
    }

    Err("Not authenticated: set PACE_TOKEN or run `pace login`".to_string())
}

pub(crate) fn resolve_auth_token() -> Result<String, String> {
    resolve_auth_token_with_source().map(|(tok, _)| tok)
}

/// Resolves an API token from `PACE_TOKEN` / `credentials.toml`, or falls back to
/// GitHub Actions OIDC (`ACTIONS_ID_TOKEN_REQUEST_URL`) for Trusted Publishing.
pub(crate) async fn resolve_publish_token(
    client: &reqwest::Client,
    audience: &str,
) -> Result<String, String> {
    if let Ok(token) = resolve_auth_token() {
        return Ok(token);
    }

    if let (Ok(req_url), Ok(req_token)) = (
        env::var("ACTIONS_ID_TOKEN_REQUEST_URL"),
        env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
    ) && !req_url.trim().is_empty()
        && !req_token.trim().is_empty()
    {
        let sep = if req_url.contains('?') { '&' } else { '?' };
        let oidc_url = format!("{}{}audience={}", req_url.trim(), sep, audience);
        let res = client
            .get(&oidc_url)
            .bearer_auth(req_token.trim())
            .send()
            .await
            .map_err(|e| format!("Failed to request GitHub OIDC token: {}", e))?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(format!(
                "Failed to obtain GitHub OIDC token ({}): {}",
                status, text
            ));
        }

        let body = res
            .json::<GitHubOidcTokenResponse>()
            .await
            .map_err(|e| format!("Invalid GitHub OIDC response: {}", e))?;
        let jwt = body.value.trim().to_string();
        if !jwt.is_empty() {
            return Ok(jwt);
        }
    }

    Err(
        "Not authenticated: set PACE_TOKEN, run `pace login`, or configure GitHub OIDC Trusted Publishing"
            .to_string(),
    )
}

async fn verify_token_with_registry(token: &str) -> Result<VerifyResponse, String> {
    let url = format!("{}/api/auth/verify", registry_base_url());
    let client = crate::resolve::build_http_client();
    let res = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", token))
        .send()
        .await
        .map_err(|e| format!("Failed to verify token with registry: {}", e))?;

    if res.status().is_success() {
        res.json::<VerifyResponse>()
            .await
            .map_err(|e| format!("Invalid verify response from registry: {}", e))
    } else {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(err) = json.get("error").and_then(|v| v.as_str())
        {
            return Err(format!("Authentication failed ({}): {}", status, err));
        }
        Err(format!("Authentication failed ({}): {}", status, text))
    }
}

fn read_token_from_stdin() -> Result<String, String> {
    use std::io::Read;
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("Failed to read token from stdin: {}", e))?;
    let trimmed = buf.trim().to_string();
    if trimmed.is_empty() {
        return Err("Authentication token from stdin cannot be empty".to_string());
    }
    Ok(trimmed)
}

fn prompt_token_interactively() -> Result<String, String> {
    use std::io::{IsTerminal, Write};
    let stdin = std::io::stdin();
    let is_tty = stdin.is_terminal();

    eprint!("Enter Pace Registry API token: ");
    std::io::stderr()
        .flush()
        .map_err(|e| format!("Failed to flush prompt: {}", e))?;

    #[cfg(unix)]
    let echoed_off = if is_tty {
        std::process::Command::new("stty")
            .arg("-echo")
            .status()
            .is_ok_and(|s| s.success())
    } else {
        false
    };

    let mut line = String::new();
    let read_res = stdin.read_line(&mut line);

    #[cfg(unix)]
    if echoed_off {
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
    }

    read_res.map_err(|e| format!("Failed to read token: {}", e))?;
    let trimmed = line.trim().to_string();
    if trimmed.is_empty() {
        return Err("Authentication token cannot be empty".to_string());
    }
    Ok(trimmed)
}

pub fn login(token: &str) -> Result<(), String> {
    let creds_path = save_credentials(token)?;
    println!("Credentials saved to {}", creds_path.display());
    Ok(())
}

pub async fn login_with_options(token: Option<&str>, with_stdin: bool) -> Result<(), String> {
    let resolved = if with_stdin {
        read_token_from_stdin()?
    } else if let Some(t) = token {
        let trimmed = t.trim().to_string();
        if trimmed.is_empty() {
            return Err("Authentication token cannot be empty".to_string());
        }
        trimmed
    } else {
        prompt_token_interactively()?
    };

    let info = verify_token_with_registry(&resolved).await?;
    let creds_path = save_credentials(&resolved)?;

    let email_part = info
        .email
        .as_deref()
        .map(|e| format!(" ({})", e))
        .unwrap_or_default();
    let scopes_part = info
        .scopes
        .as_deref()
        .map(|s| format!(" [scopes: {}]", s))
        .unwrap_or_default();

    println!("Authenticated as {}{}{}", info.name, email_part, scopes_part);
    println!("Credentials saved to {}", creds_path.display());
    Ok(())
}

pub fn logout() -> Result<(), String> {
    let pace_dir = pace_home_dir()?;
    let creds_path = pace_dir.join("credentials.toml");
    if creds_path.exists() {
        fs::remove_file(&creds_path)
            .map_err(|e| format!("Failed to remove credentials: {}", e))?;
        println!("Logged out (removed {})", creds_path.display());
    } else {
        println!("Not currently logged in.");
    }
    Ok(())
}

pub async fn whoami() -> Result<(), String> {
    let (token, source) = resolve_auth_token_with_source()?;
    let info = verify_token_with_registry(&token).await?;
    let email_part = info
        .email
        .as_deref()
        .map(|e| format!(" ({})", e))
        .unwrap_or_default();
    let scopes_part = info
        .scopes
        .as_deref()
        .map(|s| format!(" [scopes: {}]", s))
        .unwrap_or_default();
    println!("{}{}{}", info.name, email_part, scopes_part);
    println!("Token source: {}", source);
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_login_rejects_empty_token() {
        assert!(login("").is_err());
        assert!(login("   ").is_err());
    }
}
