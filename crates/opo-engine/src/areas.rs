//! Objects placed in a slab, a covering or a roof (proposal 0048): the host is cut by the void
//! the object declares, as far as the void goes.
//!
//! The object's void is one exact solid in the object's own coordinates; its z is the object's
//! own (the object reads where the host's underside is from `host.bottom`). The host loses what
//! the void takes from each of its layers: a void that stops inside the host makes a pocket, a
//! void that passes through it a hole. A void outside a layer takes nothing from it.

use opo_recipe::exact::{Body, Profile};
use serde_json::Value as Json;

use crate::{AreaPlacement, Error, Lod, SceneElement, SceneObject, cut_from, err};

/// How much of a body's height range two ranges share, in metres.
fn overlap(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[1].min(b[1]) - a[0].max(b[0])
}

/// Place the object of `a` in its host element: its parts and symbols in the world, and the
/// host's layers and body cut by its void.
pub(crate) fn place(
    a: &AreaPlacement<'_, '_>,
    host: &mut SceneElement,
    lod: Lod,
) -> Result<SceneObject, Error> {
    // The checks of the object's rules that do not hold at its place in the roof. One of
    // error severity leaves the object out and the roof uncut: its solids would be nonsense.
    let mut failed = Vec::new();
    let mut refused = false;
    if a.frame.is_some() {
        for c in a.object.object().definition().checks() {
            if matches!(a.object.value(&c.expr), Ok(Json::Bool(false))) {
                refused |= matches!(c.severity, opo_model::Severity::Error);
                failed.push(c.message.clone());
            }
        }
    }
    if refused {
        return Ok(SceneObject {
            parts: Vec::new(),
            symbols: Vec::new(),
            plan_cut: Vec::new(),
            void: None,
            void2: None,
            warnings: failed,
        });
    }
    let (sin, cos) = a.angle.to_radians().sin_cos();
    let (at, lift) = (a.at, a.elevation);
    let m = a.frame.as_ref().map(|f| f.matrix(a.angle));
    let place = move |q: [f64; 3]| match m {
        Some(m) => {
            std::array::from_fn(|i| m[i][0] * q[0] + m[i][1] * q[1] + m[i][2] * q[2] + m[i][3])
        }
        None => [
            at[0] + q[0] * cos - q[1] * sin,
            at[1] + q[0] * sin + q[1] * cos,
            q[2] + lift,
        ],
    };
    let void = a.object.void()?.map(|v| v.mapped(&place));
    let parts = a
        .object
        .model(lod)?
        .into_iter()
        .map(|mut part| {
            part.body = part.body.mapped(&place);
            part
        })
        .collect();
    let symbols = a
        .object
        .plan_symbols(lod)?
        .into_iter()
        .map(|mut s| {
            // Plan symbols stay in the plan, whatever the object's height.
            let flat = |q: [f64; 3]| {
                let [x, y, _] = place(q);
                [x, y, q[2]]
            };
            s.curves = s.curves.iter().map(|c| c.mapped(&flat)).collect();
            s.area = s.area.map(|x| x.mapped(&flat));
            s
        })
        .collect();
    let plan_cut = a
        .object
        .plan_cut(lod)?
        .into_iter()
        .map(|mut part| {
            part.body = part.body.mapped(&place);
            part
        })
        .collect();
    // A curtain wall (proposal 0059) is not cut by the object's void: its hole is in its
    // grid, from the object's main opening.
    let mut warnings = failed;
    if let Some(void) = void.as_ref().filter(|_| host.class != "IfcCurtainWall") {
        if a.frame.is_some() {
            if let Some(why) = roof_refusal(a, void) {
                warnings.push(why);
            } else {
                cut_host(a, host, void)?;
                if let Some(why) = short_void(a, host, void) {
                    warnings.push(why);
                }
            }
        } else {
            cut_host(a, host, void)?;
            // A chimney or pipe that stands where it is must reach the top of the roof.
            if let Some(why) = short_void(a, host, void) {
                warnings.push(why);
            }
        }
    }
    Ok(SceneObject {
        parts,
        symbols,
        plan_cut,
        void: void.clone(),
        void2: None,
        warnings,
    })
}

/// A hosted object of a roof whose hole the roof cannot cut (proposal 0061 §6), as the
/// warning that names the object and the edge; `None` when it can.
fn roof_refusal(a: &AreaPlacement<'_, '_>, void: &Body) -> Option<String> {
    const TOL: f64 = 1e-3;
    let frame = a.frame.as_ref()?;
    let who = a
        .label
        .clone()
        .unwrap_or_else(|| a.object.object.def.object.name.clone());
    // A vertical hole may cross a ridge, a hip or a valley, but not the eaves.
    let (lo, hi) = opo_recipe::chord::bounds(&a.object.void().ok()??)?;
    let (sin, cos) = a.angle.to_radians().sin_cos();
    let _ = (sin, cos);
    let m = frame.matrix(a.angle);
    let corners: Vec<[f64; 2]> = [
        [lo[0], lo[1]],
        [hi[0], lo[1]],
        [hi[0], hi[1]],
        [lo[0], hi[1]],
    ]
    .iter()
    .map(|c| {
        let w: [f64; 3] = std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][3]);
        frame.face_coords(w)
    })
    .collect();
    let _ = void;
    let poly = &frame.face;
    let n = poly.len();
    let inside = |p: [f64; 2]| {
        let mut c = false;
        for i in 0..n {
            let (u, v) = (poly[i], poly[(i + 1) % n]);
            if (u[1] > p[1]) != (v[1] > p[1])
                && p[0] < (v[0] - u[0]) * (p[1] - u[1]) / (v[1] - u[1]) + u[0]
            {
                c = !c;
            }
        }
        c
    };
    let dist_to_side = |p: [f64; 2], k: usize| {
        let (u, v) = (poly[k], poly[(k + 1) % n]);
        let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
        let l2 = dx * dx + dy * dy;
        let t = (((p[0] - u[0]) * dx + (p[1] - u[1]) * dy) / l2).clamp(0.0, 1.0);
        (p[0] - u[0] - t * dx).hypot(p[1] - u[1] - t * dy)
    };
    // The corners and the middles of the rectangle's sides.
    let mut pts = corners.clone();
    for k in 0..4 {
        let (u, v) = (corners[k], corners[(k + 1) % 4]);
        pts.push([(u[0] + v[0]) / 2.0, (u[1] + v[1]) / 2.0]);
    }
    for p in pts {
        let nearest = (0..n)
            .map(|k| (dist_to_side(p, k), k))
            .min_by(|x, y| x.0.total_cmp(&y.0))?;
        if !inside(p) && nearest.0 > TOL {
            let side = frame.sides[nearest.1];
            if frame.vertical && side != "eaves" {
                continue;
            }
            return Some(format!(
                "{who} in face {}: its opening crosses the {side}; it is not cut",
                frame.edge
            ));
        }
    }
    let _ = TOL;
    None
}

/// Cut each layer of `host`, and its body, by `void` (in the host's coordinates).
fn cut_host(a: &AreaPlacement<'_, '_>, host: &mut SceneElement, void: &Body) -> Result<(), Error> {
    const EPS: f64 = 1e-9;
    let Some((vlo, vhi)) = opo_recipe::chord::bounds(void) else {
        return Ok(());
    };
    let (sin, cos) = a.angle.to_radians().sin_cos();
    for layer in &mut host.layers {
        if layer.volume <= 0.0 {
            continue;
        }
        let Some((lo, hi)) = opo_recipe::chord::bounds(&layer.body) else {
            continue;
        };
        // The void must share volume with the layer: height and plan.
        let shares = overlap([lo[2], hi[2]], [vlo[2], vhi[2]]) > EPS
            && overlap([lo[0], hi[0]], [vlo[0], vhi[0]]) > EPS
            && overlap([lo[1], hi[1]], [vlo[1], vhi[1]]) > EPS;
        if !shares {
            continue;
        }
        let cut = cut_from(layer.body.clone(), void.clone());
        let lost = layer.body.volume() - cut.volume();
        layer.volume = (layer.volume - lost).max(0.0);
        // A void that goes right through the layer takes its plan area too; a pocket leaves
        // the layer under it.
        if vlo[2] <= lo[2] + EPS && vhi[2] >= hi[2] - EPS {
            let foot = if let Some(frame) = a.frame.as_ref() {
                framed_footprint(a, frame, &layer.body)?
            } else {
                opo_recipe::host::void_footprint(
                    &a.object.object.def,
                    &a.object.ev,
                    a.at,
                    [cos, sin],
                    0.0,
                    (lo[2] + hi[2]) / 2.0,
                )
                .map_err(err)?
            };
            if let Some(area) = layer.footprint.to_polygons() {
                let left = opo_recipe::joins::difference_exact(&area, &foot);
                layer.footprint = if left.0.is_empty() {
                    Profile::Union { of: Vec::new() }
                } else {
                    Profile::polygons(&left)
                };
            }
        }
        layer.body = cut;
    }
    host.body = Body::Union {
        of: host
            .layers
            .iter()
            .filter(|l| l.volume > 0.0)
            .map(|l| l.body.clone())
            .collect(),
    };
    Ok(())
}

/// The plan area a hole of an object in a roof face takes from a layer that it goes right
/// through: the section of the void swept between the layer's two faces (it is square to the
/// slope for a window, so its plan is a parallelogram-like shape, not the section itself).
fn framed_footprint(
    a: &AreaPlacement<'_, '_>,
    frame: &crate::RoofFrame,
    layer: &Body,
) -> Result<opo_recipe::MultiPolygon<f64>, Error> {
    use opo_recipe::{BooleanOps, LineString, MultiPolygon, Polygon};
    let m = frame.matrix(a.angle);
    // The layer in the object's own coordinates, for the range of z it lies in.
    let inv = {
        // Rotation columns are orthonormal: the inverse is the transpose.
        let r = |i: usize, j: usize| m[j][i];
        let t = [m[0][3], m[1][3], m[2][3]];
        std::array::from_fn::<[f64; 4], 3, _>(|i| {
            [
                r(i, 0),
                r(i, 1),
                r(i, 2),
                -(r(i, 0) * t[0] + r(i, 1) * t[1] + r(i, 2) * t[2]),
            ]
        })
    };
    let local = layer.transformed(&inv);
    let (llo, lhi) = opo_recipe::chord::bounds(&local).ok_or_else(|| Error("no layer".into()))?;
    let void = a.object.void()?.ok_or_else(|| Error("no void".into()))?;
    let (vlo, vhi) = opo_recipe::chord::bounds(&void).ok_or_else(|| Error("no void".into()))?;
    // The depth runs along the object's z, or for an object drawn as for a wall along its y;
    // the section is then the outline of the opening seen along it (its bounds).
    let wall = frame.wall_axes;
    let d = if wall { 1 } else { 2 };
    let (z0, z1) = (llo[d].max(vlo[d]), lhi[d].min(vhi[d]));
    let section = if wall {
        let r = Polygon::new(
            LineString::from(vec![
                [vlo[0], vlo[2]],
                [vhi[0], vlo[2]],
                [vhi[0], vhi[2]],
                [vlo[0], vhi[2]],
            ]),
            vec![],
        );
        MultiPolygon(vec![r])
    } else {
        opo_recipe::host::void_footprint(
            &a.object.object.def,
            &a.object.ev,
            [0.0, 0.0],
            [1.0, 0.0],
            0.0,
            (vlo[2] + vhi[2]) / 2.0,
        )
        .map_err(err)?
    };
    let world = |p: [f64; 2], z: f64| -> [f64; 2] {
        let q = if wall {
            [p[0], z, p[1]]
        } else {
            [p[0], p[1], z]
        };
        [
            m[0][0] * q[0] + m[0][1] * q[1] + m[0][2] * q[2] + m[0][3],
            m[1][0] * q[0] + m[1][1] * q[1] + m[1][2] * q[2] + m[1][3],
        ]
    };
    let mut out = MultiPolygon::<f64>(Vec::new());
    for poly in &section.0 {
        for (nth, ring) in std::iter::once(poly.exterior())
            .chain(poly.interiors())
            .enumerate()
        {
            let pts: Vec<[f64; 2]> = ring.0.iter().map(|c| [c.x, c.y]).collect();
            for z in [z0, z1] {
                let r: Vec<_> = pts.iter().map(|&p| world(p, z)).collect();
                if nth == 0 {
                    out = out.union(&MultiPolygon(vec![Polygon::new(
                        LineString::from(r),
                        vec![],
                    )]));
                }
            }
            for k in 0..pts.len().saturating_sub(1) {
                let q = [
                    world(pts[k], z0),
                    world(pts[k + 1], z0),
                    world(pts[k + 1], z1),
                    world(pts[k], z1),
                ];
                let cross = (q[1][0] - q[0][0]) * (q[3][1] - q[0][1])
                    - (q[1][1] - q[0][1]) * (q[3][0] - q[0][0]);
                if cross.abs() > 1e-12 {
                    out = out.union(&MultiPolygon(vec![Polygon::new(
                        LineString::from(q.to_vec()),
                        vec![],
                    )]));
                }
            }
        }
    }
    Ok(out)
}

/// A void of a vertical object (`host.direction: vertical`) in a roof that stops below the
/// roof over its own plan: the hole is then not through, which is almost never meant
/// (proposal 0061). The warning names the object.
fn short_void(a: &AreaPlacement<'_, '_>, host: &SceneElement, void: &Body) -> Option<String> {
    if host.class != "IfcRoof" {
        return None;
    }
    let vertical = a
        .object
        .object
        .def
        .host
        .as_ref()
        .and_then(|h| h.extra.get("direction"))
        .and_then(|d| d.as_str())
        == Some("vertical");
    if !vertical {
        return None;
    }
    let (lo, hi) = opo_recipe::chord::bounds(void)?;
    // Everything over the void's plan, above where it stops.
    let probe = Body::cuboid([lo[0], lo[1], hi[2]], [hi[0], hi[1], hi[2] + 100.0]);
    let above: f64 = host
        .layers
        .iter()
        .filter(|l| l.volume > 0.0)
        .map(|l| {
            let kept = cut_from(l.body.clone(), probe.clone());
            (l.body.volume() - kept.volume()).max(0.0)
        })
        .sum();
    if above <= 1e-6 {
        return None;
    }
    let who = a
        .label
        .clone()
        .unwrap_or_else(|| a.object.object.def.object.name.clone());
    Some(format!(
        "{who}: its opening stops below the top of the roof over its place, so the roof is not cut through; it must reach the highest point of the roof there"
    ))
}
