use std::sync::OnceLock;

use serde::Deserialize;

const EMBEDDED_LAND: &str = include_str!("render/assets/ne_50m_land.geojson");

#[derive(Deserialize)]
struct NaturalEarthCollection {
    features: Vec<NaturalEarthFeature>,
}

#[derive(Deserialize)]
struct NaturalEarthFeature {
    geometry: NaturalEarthGeometry,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum NaturalEarthGeometry {
    Polygon(Vec<Vec<[f64; 2]>>),
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
}

fn land_polygons() -> &'static [Vec<Vec<[f64; 2]>>] {
    static POLYGONS: OnceLock<Vec<Vec<Vec<[f64; 2]>>>> = OnceLock::new();
    POLYGONS.get_or_init(|| {
        let collection: NaturalEarthCollection =
            serde_json::from_str(EMBEDDED_LAND).expect("valid embedded Natural Earth GeoJSON");
        let mut polygons = Vec::new();
        for feature in collection.features {
            match feature.geometry {
                NaturalEarthGeometry::Polygon(rings) => polygons.push(rings),
                NaturalEarthGeometry::MultiPolygon(multi) => polygons.extend(multi),
            }
        }
        polygons
    })
}

pub fn is_land(latitude: f64, longitude: f64) -> bool {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return false;
    }

    land_polygons().iter().any(|rings| {
        let Some(outer) = rings.first() else {
            return false;
        };
        point_in_ring(latitude, longitude, outer)
            && !rings
                .iter()
                .skip(1)
                .any(|hole| point_in_ring(latitude, longitude, hole))
    })
}

fn point_in_ring(latitude: f64, longitude: f64, ring: &[[f64; 2]]) -> bool {
    if ring.len() < 3 {
        return false;
    }

    let mut points = Vec::with_capacity(ring.len());
    let mut previous_longitude = ring[0][0];
    let mut unwrapped_longitude = previous_longitude;
    points.push((unwrapped_longitude, ring[0][1]));
    for point in ring.iter().skip(1) {
        if !point[0].is_finite() || !point[1].is_finite() {
            return false;
        }
        let delta = (point[0] - previous_longitude + 180.0).rem_euclid(360.0) - 180.0;
        unwrapped_longitude += delta;
        points.push((unwrapped_longitude, point[1]));
        previous_longitude = point[0];
    }
    let reference_longitude = points.iter().map(|point| point.0).sum::<f64>() / points.len() as f64;
    let px =
        reference_longitude + (longitude - reference_longitude + 180.0).rem_euclid(360.0) - 180.0;

    let mut inside = false;
    let mut previous = points[points.len() - 1];
    for current in &points {
        let (x0, y0) = previous;
        let (x1, y1) = *current;
        let py = latitude;

        if point_on_segment(px, py, x0, y0, x1, y1) {
            return true;
        }
        if (y0 > py) != (y1 > py) && px < (x1 - x0) * (py - y0) / (y1 - y0) + x0 {
            inside = !inside;
        }
        previous = *current;
    }
    inside
}

fn point_on_segment(px: f64, py: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    const EPSILON: f64 = 1e-9;
    let cross = (px - x0) * (y1 - y0) - (py - y0) * (x1 - x0);
    cross.abs() <= EPSILON
        && px >= x0.min(x1) - EPSILON
        && px <= x0.max(x1) + EPSILON
        && py >= y0.min(y1) - EPSILON
        && py <= y0.max(y1) + EPSILON
}

#[cfg(test)]
mod tests {
    use super::is_land;

    #[test]
    fn land_mask_recognizes_known_cities_and_rejects_open_ocean() {
        for (latitude, longitude) in [
            (35.68, 139.69),
            (40.7829, -73.9654),
            (48.8566, 2.3522),
            (31.6295, -7.9811),
        ] {
            assert!(
                is_land(latitude, longitude),
                "expected land at {latitude},{longitude}"
            );
        }
        assert!(!is_land(0.0, -30.0), "mid-Atlantic is ocean");
        assert!(!is_land(0.0, -150.0), "mid-Pacific is ocean");
        assert!(!is_land(f64::NAN, 0.0));
    }
}
