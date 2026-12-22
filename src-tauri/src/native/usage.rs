//! Optional build-time collector. No origin means no client, identifier or prompt.
use super::*;
use storage::Workspace;

pub fn origin() -> Option<&'static str> {
    option_env!("HYPEWAVE_USAGE_ORIGIN").filter(|s| valid_origin(s))
}
fn valid_origin(value: &str) -> bool {
    value.strip_prefix("https://").is_some_and(|host| {
        !host.is_empty()
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
    })
}

impl Mixer {
    pub fn choose_usage(&mut self, enabled: bool) {
        self.s.w.usage = Some(enabled);
        self.s.w.usage_id =
            (enabled && origin().is_some()).then(|| uuid::Uuid::new_v4().simple().to_string());
        self.next_ping = None;
        self.changed();
    }
    pub fn usage_banner(&self, cx: &Cx) -> Div {
        row()
            .mx(px(20.))
            .mb(px(9.))
            .gap(px(10.))
            .p(px(10.))
            .bg(rgb(HEAD))
            .rounded(px(9.))
            .flex_shrink_0()
            .child(
                col()
                    .flex_1()
                    .child(toggle(cx, "Share basic usage counts", self.share, |v, _, _| {
                        v.share = !v.share
                    }))
                    .child(note(format!(
                        "Every 15 minutes, share a random install ID, OS family and version with {}. No audio, device names or mixer settings.",
                        origin().unwrap_or_default()
                    ))),
            )
            .child(action(cx, "Save choice", "check", true, |v, _, _| {
                v.choose_usage(v.share)
            }))
    }
    pub fn check_usage(&mut self, cx: &mut Cx) {
        let Some(domain) = origin() else { return };
        if self.s.simulated
            || self.s.dir.is_none()
            || self.s.w.usage != Some(true)
            || !self.busy.is_empty()
            || self.saving
            || self.dirty.is_some()
        {
            return;
        }
        if self.next_ping.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let Some(body) = payload(&self.s.w) else {
            self.choose_usage(true);
            return;
        };
        self.next_ping = Some(Instant::now() + Duration::from_secs(900));
        background(cx, move || {
            if let Ok(client) = reqwest::blocking::Client::builder()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
            {
                let _ = ping(&client, domain, body).send();
            }
            Ok(())
        })
        .detach();
    }
}
/// The collector only accepts plain text, and a bare body states no type.
fn ping(
    client: &reqwest::blocking::Client,
    domain: &str,
    body: String,
) -> reqwest::blocking::RequestBuilder {
    client
        .post(format!("{domain}/v1/ping"))
        .header(reqwest::header::CONTENT_TYPE, "text/plain")
        .body(body)
}
#[test]
fn check_ins_state_the_type_the_collector_requires() {
    let client = reqwest::blocking::Client::new();
    let request = ping(&client, "https://example.org", "{}".into())
        .build()
        .unwrap();
    assert_eq!(request.url().as_str(), "https://example.org/v1/ping");
    assert_eq!(request.headers()["content-type"], "text/plain");
}
fn payload(w: &Workspace) -> Option<String> {
    let id = w.usage_id.as_ref()?;
    if w.usage != Some(true) || id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        serde_json::json!({"id":id,"os":std::env::consts::OS,"version":env!("CARGO_PKG_VERSION")})
            .to_string(),
    )
}
#[test]
fn opt_out_and_private_mixer_data_never_enter_counts() {
    assert!(!valid_origin("http://example.org"));
    assert!(!valid_origin("https://example.org/path"));
    assert!(valid_origin("https://example.org"));
    let mut w = Workspace {
        usage_id: Some("e".repeat(32)),
        ..Default::default()
    };
    assert!(payload(&w).is_none());
    w.usage = Some(false);
    assert!(payload(&w).is_none());
    w.usage = Some(true);
    let v: Value = serde_json::from_str(&payload(&w).unwrap()).unwrap();
    assert_eq!(v.as_object().unwrap().len(), 3);
    assert!(v.get("id").is_some() && v.get("version").is_some() && v.get("os").is_some());
}
