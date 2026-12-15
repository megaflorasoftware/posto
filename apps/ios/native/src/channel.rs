//! Streaming responses from a running command to the host, in place of
//! Tauri's `ipc::Channel`.

use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, Deserialize, Deserializer, Visitor};
use serde::Serialize;

use crate::bridge::Bridge;

/// What Tauri's JavaScript `Channel` serializes to.
const CHANNEL_PREFIX: &str = "__CHANNEL__:";

/// The event that carries every channel message to the host, with the
/// payload `{"id": <channel id>, "message": <message>}`.
pub const CHANNEL_EVENT: &str = "channel";

thread_local! {
    static INVOKE_BRIDGE: Cell<Option<&'static Bridge>> = const { Cell::new(None) };
}

/// Runs `f` with `bridge` as where channels deserialized inside it deliver.
/// Command arguments are deserialized in here, which is how a [`Channel`]
/// reaches the host without the webview Tauri would use.
pub fn with_invoke_bridge<R>(bridge: &'static Bridge, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<&'static Bridge>);

    impl Drop for Restore {
        fn drop(&mut self) {
            INVOKE_BRIDGE.with(|current| current.set(self.0));
        }
    }

    let _restore = Restore(INVOKE_BRIDGE.with(|current| current.replace(Some(bridge))));
    f()
}

/// A command argument that streams messages back to the caller. The caller
/// passes a numeric channel id (or Tauri's `"__CHANNEL__:<id>"` string);
/// each [`Channel::send`] is emitted as [`CHANNEL_EVENT`]. A `null` channel
/// accepts and drops every message.
pub struct Channel<TSend> {
    id: u32,
    bridge: Option<&'static Bridge>,
    phantom: PhantomData<fn(TSend)>,
}

impl<TSend: Serialize> Channel<TSend> {
    pub fn send(&self, message: TSend) {
        if let Some(bridge) = self.bridge {
            bridge.emit_serialized(
                CHANNEL_EVENT,
                &Message {
                    id: self.id,
                    message,
                },
            );
        }
    }
}

#[derive(Serialize)]
struct Message<T> {
    id: u32,
    message: T,
}

impl<TSend> fmt::Debug for Channel<TSend> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Channel")
            .field("id", &self.id)
            .field("detached", &self.bridge.is_none())
            .finish()
    }
}

impl<'de, TSend> Deserialize<'de> for Channel<TSend> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Some(id) = deserializer.deserialize_any(ChannelIdVisitor)? else {
            return Ok(Self {
                id: 0,
                bridge: None,
                phantom: PhantomData,
            });
        };
        let bridge = INVOKE_BRIDGE.with(Cell::get).ok_or_else(|| {
            de::Error::custom("a Channel can only be deserialized while a command is invoked")
        })?;
        Ok(Self {
            id,
            bridge: Some(bridge),
            phantom: PhantomData,
        })
    }
}

struct ChannelIdVisitor;

impl<'de> Visitor<'de> for ChannelIdVisitor {
    type Value = Option<u32>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a channel id, \"__CHANNEL__:<id>\", or null")
    }

    fn visit_u64<E: de::Error>(self, id: u64) -> Result<Self::Value, E> {
        u32::try_from(id)
            .map(Some)
            .map_err(|_| E::custom("invalid channel ID"))
    }

    fn visit_i64<E: de::Error>(self, id: i64) -> Result<Self::Value, E> {
        u32::try_from(id)
            .map(Some)
            .map_err(|_| E::custom("invalid channel ID"))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        value
            .strip_prefix(CHANNEL_PREFIX)
            .ok_or_else(|| E::custom("invalid channel string"))?
            .parse()
            .map(Some)
            .map_err(|_| E::custom("invalid channel ID"))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::AppDirs;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    type Events = Arc<Mutex<Vec<(String, String)>>>;

    fn recording_bridge() -> (&'static Bridge, Events) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let bridge = Bridge::new(AppDirs::default(), move |event, payload| {
            sink.lock()
                .unwrap()
                .push((event.to_string(), payload.to_string()));
        });
        (Box::leak(Box::new(bridge)), events)
    }

    #[derive(Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Progress {
        done_count: u32,
    }

    #[test]
    fn sends_arrive_as_channel_events() {
        let (bridge, events) = recording_bridge();
        let channel: Channel<Progress> =
            with_invoke_bridge(bridge, || serde_json::from_value(json!(7))).unwrap();
        channel.send(Progress { done_count: 1 });
        channel.send(Progress { done_count: 2 });
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, CHANNEL_EVENT);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[1].1).unwrap(),
            json!({ "id": 7, "message": { "doneCount": 2 } })
        );
    }

    #[test]
    fn accepts_tauri_channel_strings_and_null() {
        let (bridge, events) = recording_bridge();
        let tauri: Channel<u8> =
            with_invoke_bridge(bridge, || serde_json::from_value(json!("__CHANNEL__:42"))).unwrap();
        assert_eq!(tauri.id, 42);
        let detached: Channel<u8> =
            with_invoke_bridge(bridge, || serde_json::from_value(json!(null))).unwrap();
        detached.send(1);
        assert_eq!(events.lock().unwrap().len(), 0);
    }

    #[test]
    fn rejects_channels_outside_an_invoke() {
        assert!(serde_json::from_value::<Channel<u8>>(json!(1)).is_err());
        assert!(serde_json::from_value::<Channel<u8>>(json!("1")).is_err());
    }
}
