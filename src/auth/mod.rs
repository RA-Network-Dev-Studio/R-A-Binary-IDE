use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthProvider {
    Google,
    GitHub,
}
impl AuthProvider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::GitHub => "GitHub",
        }
    }
    pub fn badge(self) -> &'static str {
        match self {
            Self::Google => "G",
            Self::GitHub => "GH",
        }
    }
    fn env_prefix(self) -> &'static str {
        match self {
            Self::Google => "RA_GOOGLE",
            Self::GitHub => "RA_GITHUB",
        }
    }
    fn color(self) -> u32 {
        match self {
            Self::Google => 0x4285F4,
            Self::GitHub => 0xA78BFA,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    pub provider: AuthProvider,
    pub display_name: String,
    pub email_or_handle: String,
    pub avatar_initials: String,
    pub avatar_accent_color: u32,
    pub connected_at: u64,
    pub demo: bool,
}
impl UserProfile {
    fn new(
        provider: AuthProvider,
        display_name: String,
        email_or_handle: String,
        demo: bool,
    ) -> Self {
        let avatar_initials = display_name
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect::<String>();
        Self {
            provider,
            display_name,
            email_or_handle,
            avatar_initials,
            avatar_accent_color: provider.color(),
            connected_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            demo,
        }
    }
}

#[derive(Default)]
pub struct AccountManager {
    pub connected_user: Option<UserProfile>,
    pending: Option<Receiver<anyhow::Result<UserProfile>>>,
}
impl AccountManager {
    pub fn restore(dir: &Path) -> Self {
        Self {
            connected_user: crate::security::read_bounded(
                &dir.join("account.session"),
                crate::security::MAX_CONFIG_BYTES,
            )
            .ok()
            .and_then(|bytes| serde_json::from_slice::<UserProfile>(&bytes).ok())
            .filter(valid_profile),
            pending: None,
        }
    }
    pub fn connect(&mut self, dir: &Path, user: UserProfile) -> anyhow::Result<()> {
        anyhow::ensure!(valid_profile(&user), "Invalid account profile");
        write_local_file(dir, "account.session", &serde_json::to_vec_pretty(&user)?)?;
        self.pending = None;
        self.connected_user = Some(user);
        Ok(())
    }
    pub fn demo_sign_in(&mut self, dir: &Path, provider: AuthProvider) -> anyhow::Result<()> {
        self.connect(
            dir,
            UserProfile::new(
                provider,
                format!("{} Demo", provider.name()),
                match provider {
                    AuthProvider::Google => "demo@example.invalid",
                    AuthProvider::GitHub => "@demo-github",
                }
                .into(),
                true,
            ),
        )
    }
    pub fn sign_out(&mut self, dir: &Path) -> io::Result<()> {
        remove_if_exists(&dir.join("account.session"))?;
        self.pending = None;
        self.connected_user = None;
        Ok(())
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn start(&mut self, provider: AuthProvider) -> anyhow::Result<()> {
        anyhow::ensure!(!self.pending(), "OAuth sign-in is already in progress");
        let client_id = std::env::var(format!("{}_CLIENT_ID", provider.env_prefix()))?;
        anyhow::ensure!(
            crate::security::safe_credential(&client_id),
            "Invalid OAuth client ID"
        );
        let secret = std::env::var(format!("{}_CLIENT_SECRET", provider.env_prefix())).ok();
        anyhow::ensure!(
            secret
                .as_deref()
                .is_none_or(crate::security::safe_credential),
            "Invalid OAuth client secret"
        );
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("oauth-loopback".into())
            .spawn(move || {
                let _ = tx.send(oauth(provider, &client_id, secret.as_deref()));
            })?;
        self.pending = Some(rx);
        Ok(())
    }
    pub fn poll(&mut self, dir: &Path) -> Option<anyhow::Result<()>> {
        let result = match self.pending.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("OAuth worker disconnected"))
            }
        };
        self.pending = None;
        Some(result.and_then(|profile| self.connect(dir, profile)))
    }
}

pub(crate) fn write_local_file(dir: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !name.is_empty()
            && Path::new(name).file_name().is_some_and(|base| base == name)
            && !name.contains(['/', '\\', ':', '\0'])
            && name != "."
            && name != "..",
        "Invalid local filename"
    );
    fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".{name}.{}.tmp", random_token()?));
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, dir.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    Ok(result?)
}

pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn valid_profile(profile: &UserProfile) -> bool {
    [
        &profile.display_name,
        &profile.email_or_handle,
        &profile.avatar_initials,
    ]
    .into_iter()
    .all(|value| {
        !value.is_empty()
            && value.len() <= 1024
            && !value.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
    }) && profile.avatar_initials.chars().count() <= 8
        && profile.avatar_accent_color <= 0xffffff
}

/// Validate the untrusted client ID and the exact loopback redirect before
/// constructing an authorization request. Encoded query delimiters are added
/// by the URL serializer, not accepted as user-supplied URL syntax.
pub fn validate_oauth_parameters(client_id: &str, redirect: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        crate::security::safe_credential(client_id),
        "Invalid OAuth client ID"
    );
    anyhow::ensure!(
        !crate::security::forbidden_url_text(redirect),
        "Invalid OAuth redirect"
    );
    let url = Url::parse(redirect).map_err(|_| anyhow::anyhow!("Invalid OAuth redirect"))?;
    anyhow::ensure!(
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && redirect.starts_with("http://127.0.0.1:")
            && url.port().is_some()
            && url.path() == "/callback"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "OAuth redirect must use the loopback callback"
    );
    Ok(())
}

pub fn validate_oauth_authorization_url(provider: AuthProvider, value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value).map_err(|_| anyhow::anyhow!("Invalid OAuth authorization URL"))?;
    let (host, path) = match provider {
        AuthProvider::Google => ("accounts.google.com", "/o/oauth2/v2/auth"),
        AuthProvider::GitHub => ("github.com", "/login/oauth/authorize"),
    };
    anyhow::ensure!(
        url.scheme() == "https"
            && url.host_str() == Some(host)
            && url.path() == path
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && !value.chars().any(|c| c.is_control()
                || c.is_whitespace()
                || matches!(c, '"' | '\\' | '|' | ';' | '`' | '$')),
        "OAuth authorization endpoint is not allowed"
    );
    let mut seen = std::collections::HashSet::new();
    let scope = match provider {
        AuthProvider::Google => "openid email profile",
        AuthProvider::GitHub => "read:user user:email",
    };
    for (name, value) in url.query_pairs() {
        anyhow::ensure!(seen.insert(name.to_string()), "Duplicate OAuth parameter");
        match name.as_ref() {
            "client_id" | "state" | "code_challenge" => anyhow::ensure!(
                crate::security::safe_credential(&value),
                "Invalid OAuth parameter"
            ),
            "redirect_uri" => validate_oauth_parameters("validated", &value)?,
            "response_type" => anyhow::ensure!(value == "code", "Invalid OAuth response type"),
            "scope" => anyhow::ensure!(value == scope, "Invalid OAuth scope"),
            "code_challenge_method" => {
                anyhow::ensure!(value == "S256", "Invalid OAuth PKCE method")
            }
            _ => anyhow::bail!("Unexpected OAuth parameter"),
        }
    }
    anyhow::ensure!(seen.len() == 7, "Missing OAuth authorization parameter");
    Ok(())
}

#[cfg(windows)]
fn open_browser(url: &Url) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            params: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let value: Vec<u16> = std::ffi::OsStr::new(url.as_str())
        .encode_wide()
        .chain([0])
        .collect();
    // SAFETY: both UTF-16 strings are NUL-terminated and live for the call; optional pointers are null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            value.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    anyhow::ensure!(result > 32, "Unable to open OAuth in the default browser");
    Ok(())
}

#[cfg(not(windows))]
fn open_browser(url: &Url) -> anyhow::Result<()> {
    std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(url.as_str())
    .spawn()?;
    Ok(())
}

async fn bounded_json(mut response: reqwest::Response) -> anyhow::Result<serde_json::Value> {
    response = response
        .error_for_status()
        .map_err(|_| anyhow::anyhow!("OAuth provider rejected the request"))?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("OAuth provider response failed"))?
    {
        anyhow::ensure!(
            chunk.len() <= crate::security::MAX_CONFIG_BYTES.saturating_sub(bytes.len()),
            "OAuth response exceeds size limit"
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid OAuth provider response"))
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn oauth(provider: AuthProvider, id: &str, secret: Option<&str>) -> anyhow::Result<UserProfile> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let redirect = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr()?.port()
    );
    let state = random_token()?;
    let verifier = random_token()?;
    let challenge = URL_SAFE_NO_PAD.encode(crate::project::crypto::sha256(verifier.as_bytes()));
    let (authorize, token_url, profile_url, scope) = match provider {
        AuthProvider::Google => (
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://oauth2.googleapis.com/token",
            "https://openidconnect.googleapis.com/v1/userinfo",
            "openid email profile",
        ),
        AuthProvider::GitHub => (
            "https://github.com/login/oauth/authorize",
            "https://github.com/login/oauth/access_token",
            "https://api.github.com/user",
            "read:user user:email",
        ),
    };
    let mut url = Url::parse(authorize)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", id),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    validate_oauth_parameters(id, &redirect)?;
    validate_oauth_authorization_url(provider, url.as_str())?;
    open_browser(&url)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let (code, mut stream) = loop {
        anyhow::ensure!(Instant::now() < deadline, "OAuth callback timed out");
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(3)))?;
                let mut line = String::new();
                use std::io::Read;
                let _ = BufReader::new((&mut stream).take(8192)).read_line(&mut line);
                let mut request = line.split_whitespace();
                let parsed = if request.next() == Some("GET") {
                    request
                        .next()
                        .filter(|path| path.starts_with("/callback?"))
                        .and_then(|path| Url::parse(&format!("http://127.0.0.1{path}")).ok())
                } else {
                    None
                };
                if let Some(callback) = parsed.filter(|u| u.path() == "/callback") {
                    let mut params = std::collections::HashMap::new();
                    let unique = callback
                        .query_pairs()
                        .into_owned()
                        .all(|(key, value)| params.insert(key, value).is_none());
                    if unique && params.get("state") == Some(&state) {
                        if let Some(code) = params
                            .get("code")
                            .filter(|code| crate::security::safe_credential(code))
                        {
                            break (code.clone(), stream);
                        }
                        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 19\r\n\r\nSign-in was denied.");
                        anyhow::bail!("OAuth authorization denied");
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                );
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(e) => return Err(e.into()),
        }
    };
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .user_agent("RA-Binary-IDE")
                .redirect_policy(reqwest::redirect::Policy::none())
                .https_only(true)
                .build()
                .map_err(|_| anyhow::anyhow!("Could not initialize OAuth HTTP client"))?;
            let mut form = vec![
                ("client_id", id),
                ("code", &code),
                ("redirect_uri", &redirect),
                ("grant_type", "authorization_code"),
                ("code_verifier", &verifier),
            ];
            if let Some(secret) = secret {
                form.push(("client_secret", secret));
            }
            let token = bounded_json(
                client
                    .post(token_url)
                    .header("Accept", "application/json")
                    .form(&form)
                    .send()
                    .await
                    .map_err(|_| anyhow::anyhow!("OAuth token exchange failed"))?,
            )
            .await?;
            let token = token["access_token"]
                .as_str()
                .filter(|token| crate::security::safe_credential(token))
                .ok_or_else(|| anyhow::anyhow!("Provider did not issue a valid access token"))?;
            let profile = bounded_json(
                client
                    .get(profile_url)
                    .bearer_auth(token)
                    .header("Accept", "application/json")
                    .send()
                    .await
                    .map_err(|_| anyhow::anyhow!("OAuth profile request failed"))?,
            )
            .await?;
            let handle = match provider {
                AuthProvider::Google => {
                    anyhow::ensure!(
                        profile["email_verified"].as_bool() == Some(true),
                        "Google email is unverified"
                    );
                    profile["email"].as_str()
                }
                AuthProvider::GitHub => profile["login"].as_str(),
            }
            .ok_or_else(|| anyhow::anyhow!("Provider profile has no account identifier"))?;
            let name = profile["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(handle);
            Ok::<_, anyhow::Error>(UserProfile::new(
                provider,
                name.into(),
                handle.into(),
                false,
            ))
        });
    let message = if result.is_ok() {
        "Sign-in complete. Return to R&A Binary IDE."
    } else {
        "Sign-in failed. Return to R&A Binary IDE."
    };
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", message.len(), message);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_badges_and_initials_match_the_connected_profile() {
        let dir = std::env::temp_dir().join(format!("ra-avatar-{}", random_token().unwrap()));
        let mut manager = AccountManager::default();
        let google = UserProfile::new(
            AuthProvider::Google,
            "Ada Lovelace".into(),
            "ada@example.invalid".into(),
            false,
        );
        manager.connect(&dir, google).unwrap();
        let user = manager.connected_user.as_ref().unwrap();
        assert_eq!(
            (user.avatar_initials.as_str(), user.provider.badge()),
            ("AL", "G")
        );
        let github = UserProfile::new(
            AuthProvider::GitHub,
            "Grace Hopper".into(),
            "grace".into(),
            false,
        );
        manager.connect(&dir, github).unwrap();
        let user = manager.connected_user.as_ref().unwrap();
        assert_eq!(
            (user.avatar_initials.as_str(), user.provider.badge()),
            ("GH", "GH")
        );
        assert_eq!(
            AccountManager::restore(&dir).connected_user,
            manager.connected_user
        );
        manager.sign_out(&dir).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_session_is_ignored() {
        let dir = std::env::temp_dir().join(format!("ra-invalid-auth-{}", random_token().unwrap()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("account.session"), b"invalid").unwrap();
        assert!(AccountManager::restore(&dir).connected_user.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn demo_profiles_persist_and_sign_out() {
        let dir = std::env::temp_dir().join(format!("ra-auth-{}", random_token().unwrap()));
        let mut manager = AccountManager::default();
        for provider in [AuthProvider::Google, AuthProvider::GitHub] {
            manager.demo_sign_in(&dir, provider).unwrap();
            let user = manager.connected_user.as_ref().unwrap();
            assert_eq!(user.provider, provider);
            assert_eq!(
                AccountManager::restore(&dir).connected_user.as_ref(),
                Some(user)
            );
            assert!(!user.avatar_initials.is_empty());
        }
        manager.sign_out(&dir).unwrap();
        assert!(AccountManager::restore(&dir).connected_user.is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
