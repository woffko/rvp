//! The names `NetworkManager` has for the active networks (M21): RVP's remote
//! control page remembers the network the user chose by its connection's
//! UUID. Read from the system bus; a system without `NetworkManager` gives
//! none, and the page goes by the interface then.

use std::collections::BTreeMap;
use std::time::Duration;

use zbus::{Connection, OwnedObjectPath, OwnedVariant};

const BUS: &str = "org.freedesktop.NetworkManager";

/// A connection's lasting ID and the name the user gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub uuid: String,
    pub name: String,
}

async fn property<T>(connection: &Connection, path: &str, interface: &str, name: &str) -> Option<T>
where
    T: TryFrom<OwnedVariant>,
{
    let answer = connection
        .call_method(
            Some(BUS),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(interface, name),
        )
        .await
        .ok()?;
    let value: OwnedVariant = answer.body().deserialize().ok()?;
    value.try_into().ok()
}

/// How long a call to `NetworkManager` may take: one that hangs must not
/// hold up the thread that also turns the page off.
const PATIENCE: Duration = Duration::from_secs(2);

/// The active connections by their interface, without the VPNs that share
/// one with the network they run through.
#[must_use]
pub fn names() -> BTreeMap<String, Name> {
    const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
    zbus::block_on(async {
        let mut names = BTreeMap::new();
        let connection = zbus::connection::Builder::system()
            .method_timeout(PATIENCE)
            .build();
        let Ok(connection) = connection.await else {
            return names;
        };
        let active: Vec<OwnedObjectPath> = property(
            &connection,
            "/org/freedesktop/NetworkManager",
            BUS,
            "ActiveConnections",
        )
        .await
        .unwrap_or_default();
        for path in active {
            if property::<bool>(&connection, path.as_str(), ACTIVE, "Vpn").await == Some(true) {
                continue;
            }
            let uuid = property::<String>(&connection, path.as_str(), ACTIVE, "Uuid").await;
            let name = property::<String>(&connection, path.as_str(), ACTIVE, "Id").await;
            let devices: Option<Vec<OwnedObjectPath>> =
                property(&connection, path.as_str(), ACTIVE, "Devices").await;
            let (Some(uuid), Some(name), Some(devices)) = (uuid, name, devices) else {
                continue;
            };
            for device in devices {
                let interface: Option<String> = property(
                    &connection,
                    device.as_str(),
                    "org.freedesktop.NetworkManager.Device",
                    "Interface",
                )
                .await;
                if let Some(interface) = interface {
                    names.insert(
                        interface,
                        Name {
                            uuid: uuid.clone(),
                            name: name.clone(),
                        },
                    );
                }
            }
        }
        names
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_named_connection_has_an_id_and_a_name() {
        let names = super::names();
        if names.is_empty() {
            eprintln!("no NetworkManager here: only its absence is checked");
        }
        for (interface, name) in names {
            eprintln!("{interface}: {name:?}");
            assert!(!interface.is_empty() && !name.name.is_empty());
            assert_eq!(name.uuid.len(), 36);
        }
    }
}
