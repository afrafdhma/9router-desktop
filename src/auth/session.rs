use crate::config::ALLOWED_HOST_SUFFIX;
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

/// High-level authentication and connectivity state tracked by the native host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Unknown,
    Checking,
    Authenticated,
    Unauthenticated,
    NetworkError { attempts: u32, message: String },
}

/// Messages sent from the injected WebView bridge script to Rust via `window.ipc.postMessage`.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcEvent {
    PageState {
        url: String,
        has_password_field: bool,
        has_captcha: bool,
    },
    SaveCredentials {
        url: String,
        username: String,
        password: String,
    },
    RetryNow,
}

/// Coordinates auto-authentication guards and network retry backoff without spawning heavy runtimes.
pub struct SessionManager {
    pub state: SessionState,
    auto_fill_attempted: bool,
    retry_attempts: u32,
    max_retries: u32,
}

impl SessionManager {
    pub fn new(max_retries: u32) -> Self {
        Self {
            state: SessionState::Unknown,
            auto_fill_attempted: false,
            retry_attempts: 0,
            max_retries,
        }
    }

    pub fn mark_authenticated(&mut self) {
        self.state = SessionState::Authenticated;
        self.retry_attempts = 0;
        self.auto_fill_attempted = false;
    }

    pub fn mark_unauthenticated(&mut self) {
        self.state = SessionState::Unauthenticated;
        self.retry_attempts = 0;
    }

    /// Returns true only once per unauthenticated session cycle to prevent infinite login loops.
    pub fn claim_auto_fill_attempt(&mut self) -> bool {
        if self.auto_fill_attempted {
            return false;
        }
        self.auto_fill_attempted = true;
        true
    }

    pub fn reset_auto_fill_guard(&mut self) {
        self.auto_fill_attempted = false;
    }

    /// Computes next exponential backoff delay for network failures, or `None` if retries are exhausted.
    pub fn next_retry_delay(&mut self, message: String) -> Option<Duration> {
        if self.retry_attempts >= self.max_retries {
            self.state = SessionState::NetworkError {
                attempts: self.retry_attempts,
                message,
            };
            return None;
        }
        self.retry_attempts += 1;
        let secs = (1u64 << (self.retry_attempts - 1).min(4)).min(30);
        self.state = SessionState::NetworkError {
            attempts: self.retry_attempts,
            message,
        };
        Some(Duration::from_secs(secs))
    }

    pub fn reset_retries(&mut self) {
        self.retry_attempts = 0;
        self.state = SessionState::Checking;
    }

    pub fn retry_attempts(&self) -> u32 {
        self.retry_attempts
    }
}

/// Strictly verify that credentials are only ever handled on the local 9router dashboard
/// or the official 9router.com HTTPS origin.
pub fn is_allowed_origin(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if parsed.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1") {
        return parsed.port_or_known_default().is_some();
    }
    parsed.scheme() == "https"
        && (host == ALLOWED_HOST_SUFFIX || host.ends_with(&format!(".{ALLOWED_HOST_SUFFIX}")))
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Lightweight initialization script injected into the WebView.
/// Uses debounced MutationObserver + DOM events (zero busy polling).
pub fn auth_bridge_script() -> &'static str {
    r#"
(function () {
  if (window.__ninerouterBridgeReady) return;
  window.__ninerouterBridgeReady = true;

  const isAllowedHost = () => {
    const h = location.hostname;
    const isLocal = location.protocol === 'http:' && (h === 'localhost' || h === '127.0.0.1');
    const isRemote = location.protocol === 'https:' && (h === '9router.com' || h.endsWith('.9router.com'));
    return isLocal || isRemote;
  };

  const post = (payload) => {
    try {
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(JSON.stringify(payload));
      }
    } catch (_) {}
  };

  let lastReport = '';
  let timer = null;

  const detectCaptcha = () => {
    return Boolean(
      document.querySelector(
        'iframe[src*="recaptcha"], iframe[src*="hcaptcha"], iframe[src*="turnstile"], .cf-turnstile, .g-recaptcha, .h-captcha'
      )
    );
  };

  const reportState = () => {
    if (!isAllowedHost()) return;
    const hasPasswordField = Boolean(document.querySelector('input[type="password"]'));
    const hasCaptcha = detectCaptcha();
    const key = `${location.href}|${hasPasswordField}|${hasCaptcha}`;
    if (key === lastReport) return;
    lastReport = key;
    post({
      type: 'page_state',
      url: location.href,
      has_password_field: hasPasswordField,
      has_captcha: hasCaptcha,
    });
  };

  const scheduleReport = () => {
    clearTimeout(timer);
    timer = setTimeout(reportState, 250);
  };

  // Capture credentials only when user explicitly submits a login form on 9router.com.
  document.addEventListener('submit', (ev) => {
    if (!isAllowedHost()) return;
    const form = ev.target;
    if (!form || !form.querySelector) return;
    const passInput = form.querySelector('input[type="password"]');
    if (!passInput || !passInput.value) return;
    const userInput = form.querySelector(
      'input[type="email"], input[name*="email" i], input[name*="user" i], input[type="text"]'
    );
    if (!userInput || !userInput.value) return;
    post({
      type: 'save_credentials',
      url: location.href,
      username: userInput.value,
      password: passInput.value,
    });
  }, true);

  window.addEventListener('load', scheduleReport);
  window.addEventListener('popstate', scheduleReport);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') scheduleReport();
  });

  const observer = new MutationObserver(scheduleReport);
  const startObserve = () => {
    if (document.documentElement) {
      observer.observe(document.documentElement, { childList: true, subtree: true });
    }
    scheduleReport();
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', startObserve, { once: true });
  } else {
    startObserve();
  }
})();
"#
}

/// Generates a safe, JSON-escaped script that fills and submits a standard login form once.
pub fn fill_and_submit_script(username: &str, password: &str) -> Result<String, String> {
    let user_json = serde_json::to_string(username).map_err(|e| format!("escape user: {e}"))?;
    let pass_json = serde_json::to_string(password).map_err(|e| format!("escape pass: {e}"))?;
    Ok(format!(
        r#"
(function () {{
  const passInput = document.querySelector('input[type="password"]');
  if (!passInput) return;
  const form = passInput.closest('form');
  const scope = form || document;
  const userInput = scope.querySelector(
    'input[type="email"], input[name*="email" i], input[name*="user" i], input[type="text"]'
  );
  if (!userInput) return;

  const setNativeValue = (el, value) => {{
    const proto = Object.getPrototypeOf(el);
    const desc = Object.getOwnPropertyDescriptor(proto, 'value');
    if (desc && desc.set) {{
      desc.set.call(el, value);
    }} else {{
      el.value = value;
    }}
    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  }};

  setNativeValue(userInput, {user_json});
  setNativeValue(passInput, {pass_json});

  const submitBtn = scope.querySelector('button[type="submit"], input[type="submit"], button');
  if (submitBtn) {{
    submitBtn.click();
  }} else if (form && typeof form.requestSubmit === 'function') {{
    form.requestSubmit();
  }}
}})();
"#
    ))
}
