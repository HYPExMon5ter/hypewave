//! OBS WebSocket v5. Only connect to IPv4 loopback after explicit user action.
//! Calls come from fixed, typed audio operations, never from backup data.
use super::{snapshot::*, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};
use tungstenite::{client::client_with_config, protocol::WebSocketConfig, Message, WebSocket};

const IO_LIMIT: Duration = Duration::from_secs(3);
const SOCKET_LIMIT: usize = 2 * 1024 * 1024;
const LOST: &str = "OBS did not respond. Reconnect and check your local WebSocket settings.";
const INVALID: &str = "OBS sent an unexpected response. Use OBS WebSocket 5 or later.";

type Request = (&'static str, Value);
pub(super) trait Obs {
    fn batch(&mut self, requests: &[Request]) -> Result<Vec<Option<Value>>>;
}

pub(super) struct Connection {
    socket: WebSocket<TcpStream>,
    sequence: u64,
    /// The exchange broke off or fell out of step. A refused request or an
    /// unexpected scene never sets this.
    lost: bool,
}

fn identify(hello: &Value, password: &str) -> Result<Value> {
    if hello["op"] != 0 || hello["d"]["rpcVersion"].as_u64().unwrap_or_default() < 1 {
        return Err(INVALID.into());
    }
    let mut message = json!({"op":1,"d":{"rpcVersion":1,"eventSubscriptions":0}});
    let auth = &hello["d"]["authentication"];
    if !auth.is_null() {
        let salt = auth["salt"]
            .as_str()
            .filter(|s| s.len() <= 256)
            .ok_or(INVALID)?;
        let challenge = auth["challenge"]
            .as_str()
            .filter(|s| s.len() <= 256)
            .ok_or(INVALID)?;
        if password.is_empty() {
            return Err("Enter your OBS WebSocket password.".into());
        }
        let hash = |a: &str, b: &str| {
            STANDARD.encode(
                Sha256::new()
                    .chain_update(a.as_bytes())
                    .chain_update(b.as_bytes())
                    .finalize(),
            )
        };
        message["d"]["authentication"] = json!(hash(&hash(password, salt), challenge));
    }
    Ok(message)
}
impl Connection {
    pub fn connect(port: u16, password: String) -> Result<Self> {
        if port == 0 || password.len() > 1024 {
            return Err("Check your local OBS port and password.".into());
        }
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let stream=TcpStream::connect_timeout(&address,IO_LIMIT).map_err(|_|"Could not connect to OBS. Check that the local WebSocket server is enabled and the port matches.")?;
        stream
            .set_read_timeout(Some(IO_LIMIT))
            .and_then(|_| stream.set_write_timeout(Some(IO_LIMIT)))
            .and_then(|_| stream.set_nodelay(true))
            .map_err(|_| LOST)?;
        let config = WebSocketConfig::default()
            .max_frame_size(Some(SOCKET_LIMIT))
            .max_message_size(Some(SOCKET_LIMIT));
        let (socket, _) = client_with_config(format!("ws://{address}/"), stream, Some(config))
            .map_err(|_| INVALID)?;
        let mut connection = Self {
            socket,
            sequence: 0,
            lost: false,
        };
        let response = identify(&connection.read()?, &password)?;
        drop(password);
        connection.write(response)?;
        let accepted = connection
            .read()
            .map_err(|_| "OBS did not accept the connection. Check the WebSocket password.")?;
        if accepted["op"] != 2 || accepted["d"]["negotiatedRpcVersion"] != 1 {
            return Err(INVALID.into());
        }
        Ok(connection)
    }
    pub fn lost(&self) -> bool {
        self.lost
    }
    fn exchange(&mut self, requests: &[Request]) -> Result<Vec<Option<Value>>> {
        self.sequence += 1;
        let id = self.sequence.to_string();
        let body = requests
            .iter()
            .map(|(method, data)| json!({"requestType":method,"requestData":data}))
            .collect::<Vec<_>>();
        self.write(json!({"op":8,"d":{"requestId":id,"executionType":0,"haltOnFailure":false,"requests":body}}))?;
        decode_batch(self.read()?, &id, requests)
    }
    fn read(&mut self) -> Result<Value> {
        let deadline = Instant::now() + IO_LIMIT;
        while Instant::now() < deadline {
            match self.socket.read().map_err(|_| LOST)? {
                Message::Text(text) => {
                    return serde_json::from_str(&text).map_err(|_| INVALID.into())
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => return Err(LOST.into()),
            }
        }
        Err(LOST.into())
    }
    fn write(&mut self, message: Value) -> Result<()> {
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|_| LOST.into())
    }
}
impl Obs for Connection {
    fn batch(&mut self, requests: &[Request]) -> Result<Vec<Option<Value>>> {
        // A late reply must not answer the next request, so any broken
        // exchange ends this connection.
        if self.lost {
            return Err(LOST.into());
        }
        let result = self.exchange(requests);
        self.lost = result.is_err();
        result
    }
}
fn decode_batch(response: Value, id: &str, requests: &[Request]) -> Result<Vec<Option<Value>>> {
    if response["op"] != 9 || response["d"]["requestId"] != id {
        return Err(INVALID.into());
    }
    let results = response["d"]["results"]
        .as_array()
        .filter(|r| r.len() == requests.len())
        .ok_or(INVALID)?;
    results
        .iter()
        .zip(requests)
        .map(|(r, (method, _))| {
            if r["requestType"] != *method {
                return Err(INVALID.into());
            }
            match r["requestStatus"]["result"].as_bool() {
                Some(true) => Ok(Some(r["responseData"].clone())),
                // OBS v5 returns InvalidResourceState when there is no replay
                // output configured. Other errors cannot establish idleness.
                Some(false)
                    if *method == "GetReplayBufferStatus"
                        && r["requestStatus"]["code"] == 604
                        && r["requestStatus"]["comment"] == "Replay buffer is not available." =>
                {
                    Ok(Some(json!({"outputActive":false})))
                }
                Some(false) => Ok(None),
                None => Err(INVALID.into()),
            }
        })
        .collect()
}

fn input_details(client: &mut impl Obs, mut source: Source) -> Result<Option<Source>> {
    let capture = supports_devices(&source.kind);
    let fields = Property::ALL
        .into_iter()
        .filter(|prop| capture || *prop != Property::Device);
    let mut requests = fields
        .clone()
        .map(|prop| (prop.spec().1, json!({"inputName":source.name})))
        .collect::<Vec<_>>();
    if capture {
        requests.push(("GetSourceActive", json!({"sourceName":source.name})));
        requests.push((
            "GetInputPropertiesListPropertyItems",
            json!({"inputName":source.name,"propertyName":"device_id"}),
        ));
    }
    let results = client.batch(&requests)?;
    for (field, response) in fields.zip(&results) {
        let Some(response) = response.as_ref() else {
            continue;
        };
        let value = if field == Property::Device {
            &response["inputSettings"]["device_id"]
        } else {
            &response[field.spec().3]
        };
        if field.valid(value) {
            source.properties.insert(field, value.clone());
        }
    }
    if !source.properties.contains_key(&Property::Volume) {
        return Ok(None);
    }
    if capture {
        source.in_program = results
            .iter()
            .rev()
            .nth(1)
            .and_then(Option::as_ref)
            .and_then(|r| r["videoActive"].as_bool());
        if let Some(items) = results
            .last()
            .and_then(|r| r.as_ref())
            .and_then(|r| r["propertyItems"].as_array())
        {
            for item in items.iter().take(512).filter(|i| i["itemEnabled"] != false) {
                if let (Some(id), Some(label)) =
                    (item["itemValue"].as_str(), item["itemName"].as_str())
                {
                    if id.is_empty() || label.is_empty() || id.len() > 1024 || label.len() > 1024 {
                        continue;
                    }
                    if source
                        .properties
                        .get(&Property::Device)
                        .is_some_and(|v| v == id)
                    {
                        source.device_label = Some(label.into());
                    }
                    source.devices.push((id.into(), label.into()));
                }
            }
        }
    }
    Ok(Some(source))
}

pub(super) fn capture(client: &mut impl Obs) -> Result<Snapshot> {
    let info = client.batch(&[
        ("GetVersion", json!({})),
        ("GetInputList", json!({})),
        ("GetSpecialInputs", json!({})),
        ("GetSceneCollectionList", json!({})),
    ])?;
    let [Some(version), Some(inputs), Some(slots), Some(collection)] = info.as_slice() else {
        return Err(INVALID.into());
    };
    let mut snapshot = Snapshot {
        obs_version: version["obsVersion"].as_str().ok_or(INVALID)?.into(),
        collection: collection["currentSceneCollectionName"]
            .as_str()
            .ok_or(INVALID)?
            .into(),
        sources: vec![],
    };
    let input_list = inputs["inputs"].as_array().ok_or(INVALID)?;
    if input_list.len() > MAX_SOURCES {
        return Err("OBS backups support up to 128 inputs per collection.".into());
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    for input in input_list {
        if Instant::now() >= deadline {
            return Err("Reading OBS audio timed out. No changes were applied.".into());
        }
        let name = input["inputName"].as_str().ok_or(INVALID)?;
        let kind = input["unversionedInputKind"]
            .as_str()
            .or_else(|| input["inputKind"].as_str())
            .ok_or(INVALID)?;
        let source = Source {
            name: name.into(),
            kind: kind.into(),
            uuid: input["inputUuid"].as_str().map(String::from),
            slot: SLOTS
                .iter()
                .find(|s| slots[**s] == name)
                .map(|slot| slot.to_string()),
            ..Default::default()
        };
        if let Some(source) = input_details(client, source)? {
            snapshot.sources.push(source);
        }
    }
    // A fresh scene collection may have no audio yet. Empty backups are
    // still rejected by Backup::validate when saving or restoring files.
    if !snapshot.sources.is_empty() {
        snapshot.validate()?;
    } else if snapshot.obs_version.is_empty() || snapshot.collection.len() > 1024 {
        return Err(INVALID.into());
    }
    Ok(snapshot)
}

pub(super) fn restore(
    client: &mut impl Obs,
    dir: &Path,
    saved: &Snapshot,
    expected: &Plan,
    selected: &[bool],
) -> Result<String> {
    let current = capture(client)?;
    let requested = diff(saved, &current)?;
    if &requested != expected
        || selected.len() != requested.changes.len()
        || !selected.iter().any(|x| *x)
    {
        return Err("OBS audio changed since the preview. Review the backup again.".into());
    }
    Backup::new(current, "Before restore", false).store(dir)?;
    let updates = requested
        .changes
        .iter()
        .zip(selected)
        .filter(|(_, selected)| **selected)
        .map(|(change, _)| change.request())
        .collect::<Vec<_>>();
    let mut applied = 0;
    for batch in updates.chunks(32) {
        let result=client.batch(batch).map_err(|_|"OBS lost contact during restore. Some changes may have applied. Reconnect and compare the Before restore backup.")?;
        applied += result.iter().filter(|entry| entry.is_some()).count();
        if result.iter().any(Option::is_none) {
            return Err(format!("OBS accepted {applied} of {} changes. Check the Before restore backup before retrying.",updates.len()));
        }
    }
    Ok(format!(
        "Restored {applied} audio settings. A Before restore backup is available."
    ))
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    #[test]
    fn identifies_and_checks_the_batch_shape_without_a_socket() {
        let hello = json!({"op":0,"d":{"rpcVersion":1}});
        let response = identify(&hello, "").unwrap();
        assert_eq!(response["d"]["eventSubscriptions"], 0);
        assert!(response["d"].get("authentication").is_none());
        let challenge = json!({"op":0,"d":{"rpcVersion":1,"authentication":{"salt":"sample","challenge":"fixture"}}});
        assert!(identify(&challenge, "").is_err());
        let response = identify(&challenge, "example").unwrap();
        assert_eq!(response["d"]["authentication"].as_str().unwrap().len(), 44);
        assert!(!response.to_string().contains("example"));
        let methods = [("GetVersion", json!({}))];
        let batch = json!({"op":9,"d":{"requestId":"1","results":[{"requestType":"GetVersion","requestStatus":{"result":true},"responseData":{"obsVersion":"31.0"}}]}});
        assert_eq!(
            decode_batch(batch.clone(), "1", &methods).unwrap()[0]
                .as_ref()
                .unwrap()["obsVersion"],
            "31.0"
        );
        assert!(decode_batch(batch.clone(), "2", &methods).is_err());
        assert!(decode_batch(batch, "1", &[("GetInputMute", json!({}))]).is_err());
    }
}
