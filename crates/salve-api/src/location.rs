//! A single WGS84 point, independent of any map or tracking service.
use std::{fmt, sync::Arc};

/// Coordinates in millionths of a degree. Debug output never contains a position.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GeoPoint {
    lat: i32,
    lon: i32,
}

impl fmt::Debug for GeoPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GeoPoint(..)")
    }
}

impl GeoPoint {
    /// Reject non-finite or out-of-range positions before rounding.
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        Some(Self { lat: (lat * 1_000_000.).round() as i32, lon: (lon * 1_000_000.).round() as i32 })
    }

    /// Parse a received geo URI. Only latitude and longitude are displayed.
    /// Accept WGS84 altitude and uncertainty, never third-party links or custom projections.
    pub fn geo_uri(uri: &str) -> Option<Self> {
        let (scheme, value) = uri.split_once(':')?;
        if !scheme.eq_ignore_ascii_case("geo") || value.len() > 256 {
            return None;
        }
        let mut parts = value.split(';');
        let mut coords = parts.next()?.split(',');
        let lat = number(coords.next()?)?;
        let lon = number(coords.next()?)?;
        if let Some(height) = coords.next() {
            number(height)?;
        }
        if coords.next().is_some() {
            return None;
        }
        let mut crs = false;
        let mut uncertainty = false;
        for item in parts {
            let (name, value) = item.split_once('=')?;
            if name.eq_ignore_ascii_case("crs") && !crs && value.eq_ignore_ascii_case("wgs84") {
                crs = true;
            } else if name.eq_ignore_ascii_case("u") && !uncertainty && number(value)? >= 0. {
                uncertainty = true;
            } else {
                return None;
            }
        }
        Self::new(lat, lon)
    }

    /// Also accept a pasted pair or decimal commas with a semicolon separator.
    pub fn from_input(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.len() > 260 {
            return None;
        }
        if value.contains(':') {
            return Self::geo_uri(value);
        }
        if let Some((lat, lon)) = value.split_once(';') {
            return Self::new(number(&lat.trim().replace(',', "."))?, number(&lon.trim().replace(',', "."))?);
        }
        let (lat, lon) = value.split_once(',').or_else(|| value.split_once(' '))?;
        Self::new(number(lat.trim())?, number(lon.trim())?)
    }

    /// A numeric pair for display, copying or a Matrix geo URI.
    pub fn coordinates(self) -> String {
        let (lat, lon) = self.degrees();
        format!("{lat:.6},{lon:.6}")
    }

    fn degrees(self) -> (f64, f64) {
        (f64::from(self.lat) / 1_000_000., f64::from(self.lon) / 1_000_000.)
    }

    /// Construct only from coordinates. No labels or received URL parameters are sent.
    pub fn map_url(self) -> String {
        let (lat, lon) = self.degrees();
        format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=16/{lat:.6}/{lon:.6}")
    }
}

fn number(value: &str) -> Option<f64> {
    let magnitude = value.strip_prefix('-').unwrap_or(value);
    if magnitude.is_empty() || !magnitude.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return None;
    }
    value.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Plain-text label and one static location. Never a subscription to a device.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    pub point: GeoPoint,
    pub label: Arc<str>,
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Place(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brazilian_pairs_and_standard_geo_uris_converge() {
        let point = GeoPoint::new(-22.91, -43.17).unwrap();
        for input in [
            "-22,91; -43,17",
            "-22.91, -43.17",
            "-22.91 , -43.17",
            "-22.91 -43.17",
            "geo:-22.91,-43.17",
            "GEO:-22.91,-43.17,2;crs=wgs84;u=10",
        ] {
            assert_eq!(GeoPoint::from_input(input), Some(point));
        }
        assert_eq!(point.coordinates(), "-22.910000,-43.170000");
        assert_eq!(
            point.map_url(),
            "https://www.openstreetmap.org/?mlat=-22.910000&mlon=-43.170000#map=16/-22.910000/-43.170000"
        );
        assert!(!format!("{point:?}").contains("22.91"));
        assert!(GeoPoint::geo_uri("geo:90,-180").is_some());
    }

    #[test]
    fn rejects_other_schemes_ranges_and_injected_parameters() {
        for input in [
            "geo:NaN,1",
            "geo:0,1e2",
            "geo:90.1,0",
            "geo:1,-181",
            "geo:1,2,3,4",
            "geo:0,0?x=3",
            "geo:0,0;crs=evil",
            "geo:0,0;u=-1",
            "geo:0,0;u=1;u=2",
            "geo:20,0\n",
            "0,0",
            "https://example.com/geo:1,2",
        ] {
            assert!(GeoPoint::geo_uri(input).is_none(), "{input}");
        }
        assert!(GeoPoint::new(f64::INFINITY, f64::NAN).is_none());
    }
}
