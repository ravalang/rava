//! Country and region from an address, using the DB-IP "IP to City Lite" database
//! (CC BY 4.0, https://db-ip.com), read with the `maxminddb` crate. Without a database
//! file there is no place.

use maxminddb::{Reader, geoip2};
use std::net::IpAddr;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Place {
    pub country: Option<String>,
    pub region: Option<String>,
}

pub trait Locate: Send + Sync {
    fn locate(&self, address: IpAddr) -> Place;
}

/// No database: every place is unknown.
pub struct Unknown;

impl Locate for Unknown {
    fn locate(&self, _address: IpAddr) -> Place {
        Place::default()
    }
}

pub struct Database(Reader<Vec<u8>>);

impl Database {
    pub fn open(path: &Path) -> Result<Database, String> {
        Reader::open_readfile(path)
            .map(Database)
            .map_err(|error| format!("{}: {error}", path.display()))
    }
}

impl Locate for Database {
    fn locate(&self, address: IpAddr) -> Place {
        let Ok(result) = self.0.lookup(address) else {
            return Place::default();
        };
        let Ok(Some(city)) = result.decode::<geoip2::City>() else {
            return Place::default();
        };
        Place {
            country: city.country.iso_code.map(str::to_owned),
            region: city
                .subdivisions
                .first()
                .and_then(|subdivision| subdivision.names.english)
                .map(str::to_owned),
        }
    }
}
