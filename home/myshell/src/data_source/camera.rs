//! Watch PipeWire node metadata, without opening a camera or reading frames.
use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;

use async_process::Command;
use futures::AsyncBufReadExt;
use futures::Stream;
use futures::StreamExt;
use futures::io::BufReader;
use serde_json::Value;

use super::DataSource;
use super::Result;

pub struct Camera;

impl DataSource for Camera {
    type Value = bool;

    fn stream(self) -> impl Stream<Item = Result<bool>> + Send + 'static {
        async_stream::stream! {
            loop {
                let updates = monitor();
                futures::pin_mut!(updates);
                while let Some(update) = updates.next().await {
                    yield update;
                }
                // Reconnect if PipeWire restarts.
                async_io::Timer::after(Duration::from_secs(2)).await;
            }
        }
    }
}

fn monitor() -> impl Stream<Item = Result<bool>> + Send {
    async_stream::try_stream! {
        let mut child = Command::new("pw-dump")
            .args(["--monitor", "--no-colors", "PipeWire:Interface:Node"])
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut active = HashSet::new();
        let mut batch = String::new();
        // The initial snapshot and subsequent changes are separate JSON arrays.
        // Only the outer closing bracket is unindented.
        while let Some(line) = lines.next().await {
            batch.push_str(&line?);
            if batch.ends_with("\n]") {
                let changes: Vec<Value> = serde_json::from_str(&batch)?;
                update_cameras(&mut active, &changes);
                batch.clear();
                yield !active.is_empty();
            } else {
                batch.push('\n');
            }
        }
        Err::<(), _>(std::io::Error::other("PipeWire monitor disconnected"))?;
    }
}

fn update_cameras(active: &mut HashSet<u64>, changes: &[Value]) {
    for node in changes {
        let Some(id) = node["id"].as_u64() else {
            continue;
        };
        let props = &node["info"]["props"];
        if props["media.class"] == "Video/Source"
            && matches!(props["device.api"].as_str(), Some("v4l2" | "libcamera"))
            && node["info"]["state"] == "running"
        {
            active.insert(id);
        } else {
            active.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ignores_idle_cameras_and_screencasts_and_handles_unplug() {
        let mut active = HashSet::new();
        let node = |id: u64, api: &str, state: &str| {
            json!({
                "id": id, "info": {"state": state, "props": {"media.class":"Video/Source", "device.api":api}}
            })
        };
        update_cameras(
            &mut active,
            &[node(1, "v4l2", "suspended"), node(2, "screen", "running")],
        );
        assert!(active.is_empty());
        update_cameras(
            &mut active,
            &[node(1, "v4l2", "running"), node(3, "libcamera", "running")],
        );
        update_cameras(&mut active, &[node(1, "v4l2", "idle")]);
        assert_eq!(active, HashSet::from([3]));
        update_cameras(&mut active, &[json!({"id":3,"info":null})]);
        assert!(active.is_empty());
    }
}
