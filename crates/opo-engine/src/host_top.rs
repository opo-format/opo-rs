//! The highest and the lowest height of a host's top surface under a hosted object
//! (proposal 0075): `host.top_max` and `host.top_min`.
//!
//! A host gives `host.top`, one height. An object that stands on the host's surface where the
//! surface is not level (a rooflight kerb on a roof that falls) reads the two heights of the
//! surface under its footprint. The footprint is the plan outline of the object's `void`, or
//! its origin when it has none; it may not itself depend on the two values, so the object is
//! evaluated first with both at `host.top`, then with the real ones, and refused if the
//! footprint moved.

use opo_recipe::exact::Body;
use opo_recipe::{BooleanOps, MultiPolygon};
use serde_json::{Map, Value as Json};

use crate::{Context, Error, Evaluated, Lod, Object, err};

/// Footprints that differ by more than this (m²) in plan area are not the same.
const SAME: f64 = 1e-9;

impl Object {
    /// Whether the object reads `host.top_max` or `host.top_min` (an input of its `host:` section
    /// with `from: "top_max"` or `from: "top_min"`, proposal 0075).
    #[must_use]
    pub fn reads_top_range(&self) -> bool {
        self.def
            .host
            .as_ref()
            .and_then(|h| h.inputs.as_ref())
            .is_some_and(|inputs| {
                inputs.iter().any(|(name, decl)| {
                    let from = decl.get("from").and_then(Json::as_str).unwrap_or(name);
                    from == "top_max" || from == "top_min"
                })
            })
    }

    /// [`Object::evaluate_in`] for an object placed in the host element `host_element` (a slab,
    /// a covering or a roof) at `at`, turned by `angle` degrees: when the object reads
    /// `host.top_max` or `host.top_min` they are given, measured under its footprint
    /// (proposal 0075). `host` is what the host provides ([`Evaluated::provides`]); the
    /// two values are left out of it when the host gives no `top`. An object that reads neither
    /// is evaluated as by [`Object::evaluate_in`].
    ///
    /// The footprint must not depend on the two values: the object is evaluated twice with
    /// them at other heights, and an error says so if its footprint moved.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_over(
        &self,
        library: &crate::Library,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
        host_element: &Evaluated<'_>,
        host: &Map<String, Json>,
        at: [f64; 2],
        angle: f64,
        context: &Context,
    ) -> Result<Evaluated<'_>, Error> {
        let top = host.get("top").and_then(Json::as_f64);
        let (true, Some(top)) = (self.reads_top_range(), top) else {
            return self.evaluate_in(library, values, inputs, Some(host), context);
        };
        let with = |max: f64, min: f64| {
            let mut h = host.clone();
            h.insert("top_max".into(), Json::from(max));
            h.insert("top_min".into(), Json::from(min));
            self.evaluate_in(library, values, inputs, Some(&h), context)
        };
        // The footprint with the two values at the host's top, and with them 1 m apart.
        let first = with(top, top)?.footprint_at(at, angle)?;
        let apart = with(top + 1.0, top - 1.0)?.footprint_at(at, angle)?;
        if !same_outline(&first, &apart) {
            return Err(Error(
                "the footprint of the object depends on host.top_max or host.top_min; it may not (proposal 0075)".into(),
            ));
        }
        let [lo, hi] = host_element.top_range_over(&first)?.unwrap_or([top, top]);
        with(hi, lo)
    }
}

fn same_outline(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> bool {
    use opo_recipe::Area;
    let d = a.difference(b).unsigned_area() + b.difference(a).unsigned_area();
    d <= SAME
}

impl Evaluated<'_> {
    /// The plan outline of this hosted object in the world, when it stands at `at` turned by
    /// `angle` degrees: the plan hull of the pieces of its `void`, or a point (a square 2 µm
    /// wide) when it has none.
    pub fn footprint_at(&self, at: [f64; 2], angle: f64) -> Result<MultiPolygon<f64>, Error> {
        use opo_recipe::{LineString, Polygon};
        let (sin, cos) = angle.to_radians().sin_cos();
        let world = |x: f64, y: f64| (at[0] + x * cos - y * sin, at[1] + x * sin + y * cos);
        let outline = match self.void()? {
            Some(void) => opo_recipe::surface::plan_outline(&void)
                .ok_or_else(|| Error("the void of the object is not made of flat faces".into()))?,
            None => {
                let e = 1e-6;
                MultiPolygon(vec![Polygon::new(
                    LineString::from(vec![(-e, -e), (e, -e), (e, e), (-e, e), (-e, -e)]),
                    vec![],
                )])
            }
        };
        Ok(MultiPolygon(
            outline
                .iter()
                .map(|p| {
                    let map = |l: &LineString<f64>| {
                        LineString::from(l.coords().map(|c| world(c.x, c.y)).collect::<Vec<_>>())
                    };
                    Polygon::new(map(p.exterior()), p.interiors().iter().map(map).collect())
                })
                .collect(),
        ))
    }

    /// The lowest and the highest height of this host's top surface over `footprint` in plan,
    /// as `[lowest, highest]` (proposal 0075). The surface is the top of the host's first layer
    /// solid, so the openings of the host are not part of it. `None` when no part of the
    /// footprint is over the surface, and when the host has no layer solids. An error when the
    /// layer's top is not made of flat faces.
    pub fn top_range_over(&self, footprint: &MultiPolygon<f64>) -> Result<Option<[f64; 2]>, Error> {
        for lod in [Lod::High, Lod::Medium, Lod::Low] {
            let parts = self.layer_parts(lod)?;
            if parts.is_empty() {
                continue;
            }
            let at = self.layer_indices(lod)?;
            let first: Vec<&Body> = parts
                .iter()
                .zip(at.iter().chain(std::iter::repeat(&0)))
                .filter(|(_, i)| **i == 0)
                .map(|(p, _)| &p.body)
                .collect();
            let mut range: Option<[f64; 2]> = None;
            for body in first {
                if let Some([lo, hi]) =
                    opo_recipe::surface::top_range(body, footprint).map_err(err)?
                {
                    range = Some(match range {
                        Some([a, b]) => [a.min(lo), b.max(hi)],
                        None => [lo, hi],
                    });
                }
            }
            return Ok(range);
        }
        Ok(None)
    }
}
