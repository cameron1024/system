//! Use Blueman's power manager so enabling Bluetooth also clears software rfkill.
use std::time::Duration;

use futures::Stream;
use futures::StreamExt;
use futures::TryStreamExt;
use zbus::Connection;
use zbus::Proxy;

use super::Data;
use super::DataSource;
use super::Result;

pub struct Bluetooth;

async fn applet() -> zbus::Result<Proxy<'static>> {
    Proxy::new_owned(
        Connection::session().await?,
        "org.blueman.Applet",
        "/org/blueman/Applet",
        "org.blueman.Applet",
    )
    .await
}

impl DataSource for Bluetooth {
    type Value = bool;

    fn stream(self) -> impl Stream<Item = Result<bool>> + Send + 'static {
        futures::stream::once(async {
            let proxy = applet().await?;
            let changes = proxy
                .receive_signal("BluetoothStatusChanged")
                .await?
                .map(|_| ());
            let owners = proxy.receive_owner_changed().await?.map(|_| ());
            let mut events = futures::stream::select(changes, owners);
            Ok::<_, super::Error>(async_stream::stream! {
                loop {
                    match proxy.call("GetBluetoothStatus", &()).await {
                        Ok(enabled) => yield Ok(enabled),
                        Err(error) => {
                            // A failed read may be the last event when the radio goes off.
                            yield Err(error.into());
                            async_io::Timer::after(Duration::from_secs(2)).await;
                            continue;
                        }
                    }
                    if events.next().await.is_none() {
                        break;
                    }
                }
            })
        })
        .try_flatten()
    }
}

impl Data<Bluetooth> {
    pub fn toggle_enabled(&mut self, cx: &mut gpui::Context<Self>) {
        let enabled = !self.state.target.unwrap_or(false);
        self.request(
            enabled,
            async move {
                applet()
                    .await?
                    .call::<_, _, ()>("SetBluetoothStatus", &(enabled,))
                    .await?;
                Ok(())
            },
            cx,
        );
    }
}
