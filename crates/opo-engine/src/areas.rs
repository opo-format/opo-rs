//! Objects placed in a slab, a covering or a roof (proposal 0048): the host is cut by the void
//! the object declares, as far as the void goes.
//!
//! The object's void is one exact solid in the object's own coordinates; its z is the object's
//! own (the object reads where the host's underside is from `host.bottom`). The host loses what
//! the void takes from each of its layers: a void that stops inside the host makes a pocket, a
//! void that passes through it a hole. A void outside a layer takes nothing from it.

use opo_recipe::exact::{Body, Profile};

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
    let (sin, cos) = a.angle.to_radians().sin_cos();
    let (at, lift) = (a.at, a.elevation);
    let place = move |q: [f64; 3]| {
        [
            at[0] + q[0] * cos - q[1] * sin,
            at[1] + q[0] * sin + q[1] * cos,
            q[2] + lift,
        ]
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
    if let Some(void) = void.as_ref().filter(|_| host.class != "IfcCurtainWall") {
        cut_host(a, host, void)?;
    }
    Ok(SceneObject {
        parts,
        symbols,
        plan_cut,
        void: void.clone(),
    })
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
            let foot = opo_recipe::host::void_footprint(
                &a.object.object.def,
                &a.object.ev,
                a.at,
                [cos, sin],
                0.0,
                (lo[2] + hi[2]) / 2.0,
            )
            .map_err(err)?;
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
