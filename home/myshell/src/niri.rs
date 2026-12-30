//! niri's IPC, for what Wayland doesn't tell clients.

use futures::AsyncBufReadExt;
use futures::AsyncWriteExt;
use serde_json::Value;
use std::collections::HashSet;

/// Subscribe only while the dashboard is mounted. The initial snapshot is
/// followed by per-stream updates (including pause/resume).
pub fn screen_capture() -> impl futures::Stream<Item = crate::data_source::Result<bool>> {
    async_stream::try_stream! {
        let path = std::env::var("NIRI_SOCKET")?;
        let stream = async_io::Async::<std::os::unix::net::UnixStream>::connect(path).await?;
        (&stream).write_all(b"\"EventStream\"\n").await?;
        let mut events = futures::io::BufReader::new(stream);
        let mut line = String::new();
        let mut active = HashSet::new();
        while events.read_line(&mut line).await? != 0 {
            if line.starts_with("{\"Cast") {
                let event: Value = serde_json::from_str(&line)?;
                update_casts(&mut active, &event);
                yield !active.is_empty();
            }
            line.clear();
        }
    }
}

fn update_casts(active: &mut HashSet<u64>, event: &Value) {
    let update = |active: &mut HashSet<u64>, cast: &Value| {
        if let Some(id) = cast["stream_id"].as_u64() {
            if cast["is_active"] == true {
                active.insert(id);
            } else {
                active.remove(&id);
            }
        }
    };
    if let Some(casts) = event["CastsChanged"]["casts"].as_array() {
        active.clear();
        for cast in casts {
            update(active, cast);
        }
    } else if let Some(id) = event["CastStopped"]["stream_id"].as_u64() {
        active.remove(&id);
    } else {
        update(active, &event["CastStartedOrChanged"]["cast"]);
    }
}

/// The focused output's name, e.g. "DP-2" (with focus-follows-mouse, the one with the pointer).
/// None if niri isn't running, or on any failure.
pub async fn focused_output() -> Option<String> {
    let reply = request("\"FocusedOutput\"\n").await?;
    Some(reply["FocusedOutput"]["name"].as_str()?.to_owned())
}

/// Internal panel's current mode in millihertz, if connected and active.
pub async fn panel_rate() -> Option<u64> {
    let reply = request("\"Outputs\"\n").await?;
    reply["Outputs"]
        .as_object()?
        .iter()
        .find_map(|(name, output)| {
            if !name.starts_with("eDP-") && !name.starts_with("LVDS-") {
                return None;
            }
            let index = output["current_mode"].as_u64()? as usize;
            output["modes"][index]["refresh_rate"].as_u64()
        })
}

async fn request(message: &str) -> Option<serde_json::Value> {
    let path = std::env::var_os("NIRI_SOCKET")?;
    let stream = async_io::Async::<std::os::unix::net::UnixStream>::connect(path)
        .await
        .ok()?;
    (&stream).write_all(message.as_bytes()).await.ok()?;
    let mut reply = String::new();
    futures::io::BufReader::new(&stream)
        .read_line(&mut reply)
        .await
        .ok()?;
    let mut reply: serde_json::Value = serde_json::from_str(&reply).ok()?;
    Some(reply.get_mut("Ok")?.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn capture_stays_active_until_last_stream_pauses_or_stops() {
        let mut active = HashSet::new();
        update_casts(
            &mut active,
            &json!({"CastsChanged":{"casts":[
                {"stream_id":1,"is_active":true}, {"stream_id":2,"is_active":true}
            ]}}),
        );
        update_casts(&mut active, &json!({"CastStopped":{"stream_id":1}}));
        assert_eq!(active, HashSet::from([2]));
        update_casts(
            &mut active,
            &json!({"CastStartedOrChanged":{"cast":{"stream_id":2,"is_active":false}}}),
        );
        assert!(active.is_empty());
    }
}
