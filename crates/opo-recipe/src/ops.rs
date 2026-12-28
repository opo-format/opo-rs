//! The recipe operations of spec §4.5 (all but `for_each` and `instance`, which the runner
//! handles because their arguments are evaluated lazily).

use geo::{BooleanOps, Coord, LineString, MultiPolygon, Polygon, unary_union};
use opo_feel::Value;
use opo_model::Op;

use crate::Error;
use crate::exact::{Body, Exact, Loop, NurbsCurve, Profile};
use crate::geometry::{Geometry, Plane, Shape, Solid, flatten, list_value};
use crate::mesh::{polygon, prism_faces, triangulate};

type V3 = [f64; 3];

thread_local! {
    /// Warnings the step just run wants the evaluation to report (`falls_solid`).
    static STEP_WARNINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The warnings the steps run since the last call left, taken.
pub(crate) fn take_step_warnings() -> Vec<String> {
    STEP_WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()))
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    scale(a, 1.0 / norm(a))
}

// ------------------------------------------------------------------ argument conversion

fn num(op: Op, name: &str, v: &Value) -> Result<f64, Error> {
    v.as_number().ok_or_else(|| {
        Error::Op(format!(
            "{}: '{name}' must be a number, got {v:?}",
            op.name()
        ))
    })
}

fn coords(op: Op, name: &str, v: &Value, dims: usize) -> Result<Vec<f64>, Error> {
    let list = v.as_list().ok_or_else(|| {
        Error::Op(format!(
            "{}: '{name}' must be a point, got {v:?}",
            op.name()
        ))
    })?;
    if list.len() < dims {
        return Err(Error::Op(format!(
            "{}: '{name}' needs {dims} coordinates",
            op.name()
        )));
    }
    list.iter().map(|x| num(op, name, x)).collect()
}

fn p2(op: Op, name: &str, v: &Value) -> Result<[f64; 2], Error> {
    let c = coords(op, name, v, 2)?;
    Ok([c[0], c[1]])
}

fn p3(op: Op, name: &str, v: &Value) -> Result<V3, Error> {
    let c = coords(op, name, v, 3)?;
    Ok([c[0], c[1], c[2]])
}

fn points2(op: Op, name: &str, v: &Value) -> Result<Vec<[f64; 2]>, Error> {
    if crate::curve_ops::is_curve_context(v) {
        let pts = crate::curve_ops::points(
            &format!("{}: '{name}'", op.name()),
            v,
            crate::curve_ops::PLAN_SAG,
        )?;
        return Ok(pts.into_iter().map(|p| [p[0], p[1]]).collect());
    }
    if let Ok(g) = flatten(v) {
        if let [
            Geometry {
                shape: Shape::Curve { points, .. },
                ..
            },
        ] = g.as_slice()
        {
            return Ok(points.clone());
        }
    }
    let list = v
        .as_list()
        .ok_or_else(|| Error::Op(format!("{}: '{name}' must be a list of points", op.name())))?;
    list.iter().map(|p| p2(op, name, p)).collect()
}

fn points3(op: Op, name: &str, v: &Value) -> Result<Vec<V3>, Error> {
    if crate::curve_ops::is_curve_context(v) {
        return crate::curve_ops::points(
            &format!("{}: '{name}'", op.name()),
            v,
            crate::curve_ops::PATH_SAG,
        );
    }
    if let Ok(g) = flatten(v) {
        if let [
            Geometry {
                shape: Shape::Curve3 { points },
                ..
            },
        ] = g.as_slice()
        {
            return Ok(points.clone());
        }
    }
    let list = v.as_list().ok_or_else(|| {
        Error::Op(format!(
            "{}: '{name}' must be a list of 3D points",
            op.name()
        ))
    })?;
    list.iter().map(|p| p3(op, name, p)).collect()
}

fn opt_num(op: Op, name: &str, v: Option<&Value>, default: f64) -> Result<f64, Error> {
    match v {
        None | Some(Value::Null) => Ok(default),
        Some(x) => num(op, name, x),
    }
}

fn regions(v: &Value) -> Result<Vec<(Plane, MultiPolygon<f64>)>, Error> {
    flatten(v)?
        .into_iter()
        .map(|g| match g.shape {
            Shape::Region { plane, shape } => Ok((plane, shape)),
            other => Err(Error::Op(format!(
                "expected a region, got {}",
                kind(&other)
            ))),
        })
        .collect()
}

fn kind(s: &Shape) -> &'static str {
    match s {
        Shape::Region { .. } => "region",
        Shape::Curve { .. } => "curve",
        Shape::Curve3 { .. } => "3D curve",
        Shape::Solid(_) => "solid",
        Shape::Face(_) => "face",
        Shape::Text { .. } => "text",
    }
}

/// A region whose edges are all straight: its polygons are its exact form.
fn flat_region(plane: Plane, shape: MultiPolygon<f64>) -> Value {
    let exact = Exact::Profile {
        plane,
        profile: Profile::polygons(&shape),
    };
    Geometry::new(Shape::Region { plane, shape })
        .with_exact(Some(exact))
        .into_value()
}

/// The exact profiles of region values, `None` if any has none.
fn exact_profiles(v: &Value) -> Result<Option<Vec<Profile>>, Error> {
    Ok(flatten(v)?
        .into_iter()
        .map(|g| match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        })
        .collect())
}

/// Whether every curve of a profile is straight.
pub(crate) fn polygonal(p: &Profile) -> bool {
    match p {
        Profile::Area { outer, holes } => std::iter::once(outer)
            .chain(holes)
            .all(|l| l.0.iter().all(|c| c.degree == 1)),
        Profile::Union { of } => of.iter().all(polygonal),
        Profile::Difference { from, minus } => polygonal(from) && minus.iter().all(polygonal),
    }
}

/// A region with curved edges, one area, minus areas that all lie inside it: the exact profile
/// is the area with holes. It is that when the polygon result is one polygon with a ring for
/// each area taken away (so none reached the edge or another).
fn area_with_holes(
    from: &[Profile],
    minus: &[Profile],
    shape: &MultiPolygon<f64>,
) -> Option<Profile> {
    let [Profile::Area { outer, holes }] = from else {
        return None;
    };
    if !holes.is_empty() || shape.0.len() != 1 || shape.0[0].interiors().len() != minus.len() {
        return None;
    }
    let mut new = Vec::with_capacity(minus.len());
    for m in minus {
        let Profile::Area { outer: o, holes: h } = m else {
            return None;
        };
        if !h.is_empty() {
            return None;
        }
        new.push(o.reversed());
    }
    Some(Profile::Area {
        outer: outer.clone(),
        holes: new,
    })
}

fn exact_curves(plane: Plane, curves: Vec<NurbsCurve>) -> Option<Exact> {
    Some(Exact::Curves { plane, curves })
}

/// Union of polygons; also repairs self-intersections (as a zero buffer does). A single
/// valid polygon is returned as it is: the polygon library snaps coordinates to a grid, so
/// skipping it keeps simple shapes exact.
pub(crate) fn normalise(polys: &[Polygon<f64>]) -> MultiPolygon<f64> {
    use geo::Validation;
    match polys {
        [p] if p.is_valid() => MultiPolygon(vec![p.clone()]),
        _ => unary_union(polys.iter()),
    }
}

/// Union of several shapes (see [`normalise`]).
fn union_all<'a>(shapes: impl IntoIterator<Item = &'a MultiPolygon<f64>>) -> MultiPolygon<f64> {
    let polys: Vec<Polygon<f64>> = shapes
        .into_iter()
        .flat_map(|m| m.0.iter().cloned())
        .collect();
    normalise(&polys)
}

fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        // Whole numbers without a decimal point (a tread number reads "7", not "7.0").
        Value::Number(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{}", *x as i64),
        other => other.to_json().to_string(),
    }
}

// ------------------------------------------------------------------ dispatch

/// Apply an operation to positional arguments (in the order of [`Op::arguments`]); a missing
/// optional argument is `null`.
pub(crate) fn apply(op: Op, plane: Plane, a: &[Value]) -> Result<Value, Error> {
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    Ok(match op {
        Op::Rectangle => {
            let ([x0, y0], [x1, y1]) = (p2(op, "min", arg(0))?, p2(op, "max", arg(1))?);
            flat_region(
                plane,
                MultiPolygon(vec![polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])]),
            )
        }
        Op::Polygon if crate::curve_ops::is_curve_context(arg(0)) => {
            crate::curve_ops::region(plane, arg(0))?
        }
        Op::Polygon => flat_region(
            plane,
            normalise(&[polygon(&points2(op, "points", arg(0))?)]),
        ),
        Op::Region => crate::curve_ops::region(plane, arg(0))?,
        Op::Circle => {
            let (c, r) = (p2(op, "center", arg(0))?, num(op, "radius", arg(1))?);
            let segments = opt_num(op, "segments", a.get(2), 48.0)? as i64;
            // A 4q-gon with q = max(4, segments ÷ 4), as a buffered point.
            let n = 4 * (segments / 4).max(4);
            let pts: Vec<[f64; 2]> = (0..n)
                .map(|k| {
                    let t = std::f64::consts::TAU * k as f64 / n as f64;
                    [c[0] + r * t.cos(), c[1] + r * t.sin()]
                })
                .collect();
            let exact = Exact::Profile {
                plane,
                profile: Profile::Area {
                    outer: Loop::circle(c, r, 0.0),
                    holes: Vec::new(),
                },
            };
            Geometry::new(Shape::Region {
                plane,
                shape: MultiPolygon(vec![polygon(&pts)]),
            })
            .with_exact(Some(exact))
            .into_value()
        }
        Op::Polyline if crate::curve_ops::is_curve_context(arg(0)) => {
            let pts = points2(op, "points", arg(0))?;
            let exact = crate::curve_ops::exact_plan_curves("polyline: 'points'", arg(0))?
                .and_then(|c| exact_curves(plane, c));
            Geometry::new(Shape::Curve { plane, points: pts })
                .with_exact(exact)
                .into_value()
        }
        Op::Polyline | Op::Line => {
            let pts = if op == Op::Line {
                vec![p2(op, "start", arg(0))?, p2(op, "end", arg(1))?]
            } else {
                points2(op, "points", arg(0))?
            };
            let lines = pts
                .windows(2)
                .map(|w| NurbsCurve::line([w[0][0], w[0][1], 0.0], [w[1][0], w[1][1], 0.0]))
                .filter(|c| c.knots[3] > 1e-12)
                .collect();
            Geometry::new(Shape::Curve { plane, points: pts })
                .with_exact(exact_curves(plane, lines))
                .into_value()
        }
        Op::Arc => {
            let (c, r) = (p2(op, "center", arg(0))?, num(op, "radius", arg(1))?);
            let (a0, a1) = (
                num(op, "start_angle", arg(2))?,
                num(op, "end_angle", arg(3))?,
            );
            let segments = opt_num(op, "segments", a.get(4), 32.0)?;
            let n = ((segments * (a1 - a0).abs() / 360.0).floor() as usize + 2).max(2);
            let pts = (0..n)
                .map(|k| {
                    let t = (a0 + (a1 - a0) * k as f64 / (n - 1) as f64).to_radians();
                    [c[0] + r * t.cos(), c[1] + r * t.sin()]
                })
                .collect();
            let arc = NurbsCurve::arc(c, r, a0.to_radians(), (a1 - a0).to_radians(), 0.0);
            Geometry::new(Shape::Curve { plane, points: pts })
                .with_exact(exact_curves(plane, vec![arc]))
                .into_value()
        }
        Op::Band
            if crate::curve_ops::is_curve_context(arg(0))
                && !crate::curve_ops::is_straight(arg(0)) =>
        {
            crate::curve_ops::band(
                plane,
                arg(0),
                num(op, "left", arg(1))?,
                num(op, "right", arg(2))?,
            )?
        }
        Op::Band => {
            let path = points2(op, "path", arg(0))?;
            let (l, r) = (num(op, "left", arg(1))?, num(op, "right", arg(2))?);
            let mut ring = offset(&path, l);
            ring.extend(offset(&path, r).into_iter().rev());
            flat_region(plane, normalise(&[polygon(&ring)]))
        }
        Op::Offset => {
            let join = opo_feel::offset::join_of(a.get(2)).map_err(Error::Op)?;
            crate::curve_ops::offset(arg(0), num(op, "distance", arg(1))?, join)?
        }
        Op::Bounds => crate::curve_ops::bounds(arg(0))?,
        Op::Difference if is_solid_operand(arg(0)) || is_solid_operand(arg(1)) => {
            difference_solids(arg(0), arg(1))?
        }
        Op::Difference => {
            let a_regions = regions(arg(0))?;
            let Some(&(p, _)) = a_regions.first() else {
                return Err(Error::Op("difference: 'a' is empty".into()));
            };
            let sa = union_all(a_regions.iter().map(|(_, s)| s));
            let b_regions = regions(arg(1))?;
            let shape = if b_regions.is_empty() {
                sa
            } else {
                sa.difference(&union_all(b_regions.iter().map(|(_, s)| s)))
            };
            let exact = match (exact_profiles(arg(0))?, exact_profiles(arg(1))?) {
                (Some(a), Some(b)) if a.iter().chain(&b).all(polygonal) => {
                    Some(Profile::polygons(&shape))
                }
                // Nothing taken away: the region as it is.
                (Some(mut a), Some(b)) if b.is_empty() && a.len() == 1 => Some(a.remove(0)),
                (Some(a), Some(b)) if let Some(p) = area_with_holes(&a, &b, &shape) => Some(p),
                (Some(mut a), Some(b)) => Some(Profile::Difference {
                    from: Box::new(if a.len() == 1 {
                        a.remove(0)
                    } else {
                        Profile::Union { of: a }
                    }),
                    minus: b,
                }),
                _ => None,
            };
            Geometry::new(Shape::Region { plane: p, shape })
                .with_exact(exact.map(|profile| Exact::Profile { plane: p, profile }))
                .into_value()
        }
        Op::Union => {
            let items = flatten(arg(0))?;
            let same_plane = items
                .iter()
                .all(|g| matches!(g.shape, Shape::Region { .. }))
                && items.windows(2).all(|w| match (&w[0].shape, &w[1].shape) {
                    (Shape::Region { plane: a, .. }, Shape::Region { plane: b, .. }) => a == b,
                    _ => false,
                });
            if !items.is_empty() && same_plane {
                let rs = regions(arg(0))?;
                let shape = union_all(rs.iter().map(|(_, s)| s));
                let exact = exact_profiles(arg(0))?.map(|of| {
                    if of.iter().all(polygonal) {
                        Profile::polygons(&shape)
                    } else {
                        Profile::Union { of }
                    }
                });
                Geometry::new(Shape::Region {
                    plane: rs[0].0,
                    shape,
                })
                .with_exact(exact.map(|profile| Exact::Profile {
                    plane: rs[0].0,
                    profile,
                }))
                .into_value()
            } else {
                list_value(items)
            }
        }
        Op::BoundaryCurves => {
            let mut out = Vec::new();
            for g in flatten(arg(0))? {
                let Shape::Region { plane: p, shape } = &g.shape else {
                    return Err(Error::Op(format!(
                        "expected a region, got {}",
                        kind(&g.shape)
                    )));
                };
                let areas = match &g.exact {
                    Some(Exact::Profile {
                        profile: Profile::Area { outer, holes },
                        ..
                    }) => Some(
                        std::iter::once(outer.clone())
                            .chain(holes.clone())
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                };
                // A disc cut by straight edges: its boundary is arcs and pieces of lines.
                if let Some(Exact::Profile {
                    profile: Profile::Difference { from, minus },
                    ..
                }) = &g.exact
                    && let Some(loops) = crate::clip::disc_minus_polygons(from, minus)
                {
                    for l in loops {
                        let mut pts: Vec<[f64; 2]> = l
                            .faceted(24)
                            .0
                            .iter()
                            .map(|c| [c.points[0][0], c.points[0][1]])
                            .collect();
                        pts.push(pts[0]);
                        out.push(
                            Geometry::new(Shape::Curve {
                                plane: *p,
                                points: pts,
                            })
                            .with_exact(exact_curves(*p, l.0))
                            .into_value(),
                        );
                    }
                    continue;
                }
                let straight = g.exact.as_ref().is_some_and(
                    |e| matches!(e, Exact::Profile { profile, .. } if polygonal(profile)),
                );
                let rings: Vec<_> = shape
                    .0
                    .iter()
                    .flat_map(|poly| std::iter::once(poly.exterior()).chain(poly.interiors()))
                    .collect();
                for (i, ring) in rings.iter().enumerate() {
                    let pts: Vec<[f64; 2]> = ring.coords().map(|c| [c.x, c.y]).collect();
                    let exact = if straight {
                        let p3: Vec<[f64; 3]> = pts.iter().map(|q| [q[0], q[1], 0.0]).collect();
                        Some(Loop::polygon(&p3).0)
                    } else {
                        areas
                            .as_ref()
                            .filter(|a| a.len() == rings.len())
                            .map(|a| a[i].0.clone())
                    };
                    out.push(
                        Geometry::new(Shape::Curve {
                            plane: *p,
                            points: pts,
                        })
                        .with_exact(exact.and_then(|c| exact_curves(*p, c)))
                        .into_value(),
                    );
                }
            }
            Value::List(out)
        }
        Op::Text => {
            let at = p2(op, "at", arg(0))?;
            let height = opt_num(op, "height", a.get(2), 0.0025)?;
            Geometry::new(Shape::Text {
                plane,
                at,
                value: display(arg(1)),
                height,
            })
            .into_value()
        }
        Op::Extrude => extrude(arg(0), num(op, "from", arg(1))?, num(op, "to", arg(2))?)?,
        Op::Sweep if crate::curve_ops::is_curve_context(arg(1)) => crate::curve_ops::sweep(
            arg(0),
            arg(1),
            opt_num(op, "roll", a.get(2), 0.0)?,
            &Ends::read(op, &a[2.min(a.len())..])?,
        )?,
        Op::Sweep => sweep(
            arg(0),
            &points3(op, "path", arg(1))?,
            opt_num(op, "roll", a.get(2), 0.0)?,
            &Ends::read(op, &a[2.min(a.len())..])?,
        )?,
        Op::Face => {
            let holes = a.get(1).filter(|h| !matches!(h, Value::Null));
            let region = match holes {
                Some(h) => apply(Op::Difference, plane, &[arg(0).clone(), h.clone()])?,
                None => arg(0).clone(),
            };
            face(&region)?
        }
        Op::Loft => {
            let list = arg(0).as_list().ok_or_else(|| {
                Error::Op("loft: 'sections' must be a list of closed 3D point lists".into())
            })?;
            let sections = list
                .iter()
                .map(|v| points3(op, "sections", v))
                .collect::<Result<Vec<_>, _>>()?;
            loft(&sections)?
        }
        Op::Polyhedron => {
            let list = arg(0).as_list().ok_or_else(|| {
                Error::Op("polyhedron: 'faces' must be a list of lists of 3D points".into())
            })?;
            let faces = list
                .iter()
                .map(|v| points3(op, "faces", v))
                .collect::<Result<Vec<_>, _>>()?;
            polyhedron(&faces)?
        }
        Op::FallsSolid => falls_solid_step(a, plane)?,
        Op::SpiralStep => {
            let center = coords(op, "center", arg(0), 2)?;
            if center.len() != 2 {
                return Err(Error::Op("spiral_step: 'center' needs [x, y]".into()));
            }
            let bottom = coords(op, "bottom", arg(6), 2)?;
            if bottom.len() != 2 {
                return Err(Error::Op(
                    "spiral_step: 'bottom' needs two heights [at the first edge, at the second]"
                        .into(),
                ));
            }
            let body = crate::exact::spiral_step_check(
                [center[0], center[1]],
                num(op, "inner", arg(1))?,
                num(op, "outer", arg(2))?,
                num(op, "start", arg(3))?,
                num(op, "angle", arg(4))?,
                num(op, "top", arg(5))?,
                [bottom[0], bottom[1]],
            )
            .map_err(|why| Error::Op(format!("spiral_step: {why}")))?;
            let solid = spiral_step_mesh(&body);
            list_value(vec![
                Geometry::new(Shape::Solid(solid)).with_exact(Some(Exact::Body { body })),
            ])
        }
        Op::Revolve => {
            let (c, k) = (p3(op, "center", arg(1))?, unit(p3(op, "axis", arg(2))?));
            let angle = num(op, "angle", arg(3))?;
            let segments = opt_num(op, "segments", a.get(4), 24.0)?;
            let rise = opt_num(op, "rise", a.get(5), 0.0)?;
            revolve(arg(0), c, k, angle, segments, rise)?
        }
        Op::Box => {
            let (lo, hi) = (p3(op, "min", arg(0))?, p3(op, "max", arg(1))?);
            let rect = apply(
                Op::Rectangle,
                Plane::Xy,
                &[point(&lo[..2]), point(&hi[..2])],
            )?;
            extrude(&rect, lo[2], hi[2])?
        }
        Op::Cylinder => {
            let (s, e, r) = (
                p3(op, "start", arg(0))?,
                p3(op, "end", arg(1))?,
                num(op, "radius", arg(2))?,
            );
            let segments = opt_num(op, "segments", a.get(3), 24.0)?;
            let disc = apply(
                Op::Circle,
                Plane::Yz,
                &[
                    point(&[0.0, 0.0]),
                    Value::Number(r),
                    Value::Number(segments),
                ],
            )?;
            let swept = flatten(&sweep(&disc, &[s, e], 0.0, &Ends::default())?)?;
            let body = Body::cylinder(s, e, r);
            list_value(
                swept
                    .into_iter()
                    .enumerate()
                    .map(|(i, g)| {
                        let b = if i == 0 {
                            body.clone()
                        } else {
                            Some(Body::Union { of: Vec::new() })
                        };
                        g.with_exact(b.map(|body| Exact::Body { body }))
                    })
                    .collect(),
            )
        }
        Op::Path3 => Geometry::new(Shape::Curve3 {
            points: points3(op, "points", arg(0))?,
        })
        .into_value(),
        Op::Move => {
            let by = coords(op, "by", arg(1), 2)?;
            let items = flatten(arg(0))?;
            if by.len() == 2 {
                list_value(transform_2d(items, |[u, v]| [u + by[0], v + by[1]])?)
            } else {
                let by = [by[0], by[1], by[2]];
                list_value(transform_3d(items, |p| add(p, by), false)?)
            }
        }
        Op::Rotate => {
            let c = coords(op, "center", arg(1), 2)?;
            let t = num(op, "angle", arg(2))?.to_radians();
            let (cs, sn) = (t.cos(), t.sin());
            let items = flatten(arg(0))?;
            if !matches!(arg(3), Value::Null) {
                // Proposal 0020: a 3D turn about the line through `center` along `axis`.
                let axis = coords(op, "axis", arg(3), 3)?;
                if axis.len() != 3 {
                    return Err(Error::Op("rotate: 'axis' needs 3 coordinates".into()));
                }
                let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
                if len < 1e-9 {
                    return Err(Error::Op("rotate: 'axis' has no direction".into()));
                }
                if c.len() != 3 {
                    return Err(Error::Op(
                        "rotate: 'axis' needs a 3D 'center' (three coordinates)".into(),
                    ));
                }
                let k = [axis[0] / len, axis[1] / len, axis[2] / len];
                let o = [c[0], c[1], c[2]];
                return Ok(list_value(
                    transform_3d(
                        items,
                        |p| {
                            // Rodrigues: v cos t + (k x v) sin t + k (k . v) (1 - cos t).
                            let v = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
                            let kv = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
                            let cr = [
                                k[1] * v[2] - k[2] * v[1],
                                k[2] * v[0] - k[0] * v[2],
                                k[0] * v[1] - k[1] * v[0],
                            ];
                            [
                                o[0] + v[0] * cs + cr[0] * sn + k[0] * kv * (1.0 - cs),
                                o[1] + v[1] * cs + cr[1] * sn + k[1] * kv * (1.0 - cs),
                                o[2] + v[2] * cs + cr[2] * sn + k[2] * kv * (1.0 - cs),
                            ]
                        },
                        false,
                    )
                    .map_err(|e| match e {
                        Error::Op(m) => {
                            Error::Op(format!("rotate: 'axis' is for 3D geometry; {m}"))
                        }
                        other => other,
                    })?,
                ));
            }
            if c.len() == 2 {
                list_value(transform_2d(items, |[u, v]| {
                    let (x, y) = (u - c[0], v - c[1]);
                    [c[0] + x * cs - y * sn, c[1] + x * sn + y * cs]
                })?)
            } else {
                list_value(transform_3d(
                    items,
                    |p| {
                        let (x, y) = (p[0] - c[0], p[1] - c[1]);
                        [c[0] + x * cs - y * sn, c[1] + x * sn + y * cs, p[2]]
                    },
                    false,
                )?)
            }
        }
        Op::Mirror => {
            let axis = match arg(1) {
                Value::String(s) if s == "x" || s == "y" => s.clone(),
                other => {
                    return Err(Error::Op(format!(
                        "mirror: axis must be \"x\" or \"y\", got {other:?}"
                    )));
                }
            };
            let items = flatten(arg(0))?;
            let flat2d = items.iter().any(|g| {
                matches!(
                    g.shape,
                    Shape::Region { .. } | Shape::Curve { .. } | Shape::Text { .. }
                )
            });
            let x = axis == "x";
            if flat2d {
                list_value(transform_2d(
                    items,
                    |[u, v]| if x { [-u, v] } else { [u, -v] },
                )?)
            } else {
                list_value(transform_3d(
                    items,
                    |p| {
                        if x {
                            [-p[0], p[1], p[2]]
                        } else {
                            [p[0], -p[1], p[2]]
                        }
                    },
                    true,
                )?)
            }
        }
        Op::ForEach | Op::Instance | Op::Grid | Op::Reported => {
            return Err(Error::Op(format!("{} is handled by the runner", op.name())));
        }
        // `Op` is `#[non_exhaustive]`: an operation this crate does not know yet.
        other => return Err(Error::Op(format!("{} is not supported", other.name()))),
    })
}

fn point(c: &[f64]) -> Value {
    Value::List(c.iter().map(|x| Value::Number(*x)).collect())
}

// ------------------------------------------------------------------ 2D helpers

/// The band between two offsets of an open polyline (as the `band` operation).
pub(crate) fn band_region(path: &[[f64; 2]], left: f64, right: f64) -> MultiPolygon<f64> {
    let mut ring = offset(path, left);
    ring.extend(offset(path, right).into_iter().rev());
    normalise(&[polygon(&ring)])
}

/// Offset an open polyline by `d` (positive = left of the direction of travel) with mitred
/// joins; a join longer than 10 × |d| is bevelled.
fn offset(path: &[[f64; 2]], d: f64) -> Vec<[f64; 2]> {
    if d.abs() < 1e-12 || path.len() < 2 {
        return path.to_vec();
    }
    let normal = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt();
        [-dy / l, dx / l]
    };
    let segs: Vec<[f64; 2]> = path
        .windows(2)
        .filter(|w| w[0] != w[1])
        .map(|w| normal(w[0], w[1]))
        .collect();
    let pts: Vec<[f64; 2]> = {
        let mut p = vec![path[0]];
        for q in &path[1..] {
            if p.last() != Some(q) {
                p.push(*q);
            }
        }
        p
    };
    if segs.is_empty() {
        return path.to_vec();
    }
    let mut out = vec![[pts[0][0] + d * segs[0][0], pts[0][1] + d * segs[0][1]]];
    for j in 1..pts.len() - 1 {
        let (n0, n1) = (segs[j - 1], segs[j]);
        let c = n0[0] * n1[0] + n0[1] * n1[1];
        let p = pts[j];
        if c > 1.0 - 1e-12 {
            out.push([p[0] + d * n0[0], p[1] + d * n0[1]]);
        } else if (2.0 / (1.0 + c)).sqrt() > 10.0 {
            out.push([p[0] + d * n0[0], p[1] + d * n0[1]]);
            out.push([p[0] + d * n1[0], p[1] + d * n1[1]]);
        } else {
            let k = d / (1.0 + c);
            out.push([p[0] + k * (n0[0] + n1[0]), p[1] + k * (n0[1] + n1[1])]);
        }
    }
    let last = pts[pts.len() - 1];
    let n = segs[segs.len() - 1];
    out.push([last[0] + d * n[0], last[1] + d * n[1]]);
    out
}

fn map_ring(ls: &LineString<f64>, f: &impl Fn([f64; 2]) -> [f64; 2]) -> LineString<f64> {
    LineString::from(
        ls.coords()
            .map(|c| {
                let [x, y] = f([c.x, c.y]);
                Coord { x, y }
            })
            .collect::<Vec<_>>(),
    )
}

/// Apply a 2D map to regions, curves and text; solids and 3D curves pass unchanged.
fn transform_2d(
    items: Vec<Geometry>,
    f: impl Fn([f64; 2]) -> [f64; 2],
) -> Result<Vec<Geometry>, Error> {
    Ok(items
        .into_iter()
        .map(|mut g| {
            let f3 = |p: [f64; 3]| {
                let [u, v] = f([p[0], p[1]]);
                [u, v, p[2]]
            };
            g.exact = match g.exact.take() {
                Some(Exact::Profile { plane, profile }) => Some(Exact::Profile {
                    plane,
                    profile: profile.mapped(&f3),
                }),
                Some(Exact::Curves { plane, curves }) => Some(Exact::Curves {
                    plane,
                    curves: curves.iter().map(|c| c.mapped(&f3)).collect(),
                }),
                other => other,
            };
            g.shape = match g.shape {
                Shape::Region { plane, shape } => Shape::Region {
                    plane,
                    shape: MultiPolygon(
                        shape
                            .0
                            .iter()
                            .map(|p| {
                                Polygon::new(
                                    map_ring(p.exterior(), &f),
                                    p.interiors().iter().map(|r| map_ring(r, &f)).collect(),
                                )
                            })
                            .collect(),
                    ),
                },
                Shape::Curve { plane, points } => Shape::Curve {
                    plane,
                    points: points.into_iter().map(&f).collect(),
                },
                Shape::Text {
                    plane,
                    at,
                    value,
                    height,
                } => Shape::Text {
                    plane,
                    at: f(at),
                    value,
                    height,
                },
                other => other,
            };
            g
        })
        .collect())
}

/// A mesh with its points mapped; a mirror also flips the triangles.
fn move_mesh(s: Solid, f: &impl Fn(V3) -> V3, mirror: bool) -> Solid {
    let mut faces = s.faces;
    if mirror {
        faces.iter_mut().for_each(|t| t.swap(1, 2));
    }
    Solid {
        points: s.points.into_iter().map(f).collect(),
        faces,
    }
}

/// Apply a 3D map to solids and 3D curves; 2D geometry is an error. A mirror also flips the
/// faces so they stay outward.
fn transform_3d(
    items: Vec<Geometry>,
    f: impl Fn(V3) -> V3,
    mirror: bool,
) -> Result<Vec<Geometry>, Error> {
    items
        .into_iter()
        .map(|mut g| {
            g.exact = match g.exact.take() {
                Some(Exact::Body { body }) => {
                    if body.has_spiral_step() && !crate::exact::keeps_vertical(&f) {
                        return Err(Error::Op(
                            "a spiral step (proposal 0063) can be moved, turned about a vertical axis and mirrored in a vertical plane, not tilted or flipped over".into(),
                        ));
                    }
                    Some(Exact::Body {
                        body: body.mapped(&f),
                    })
                }
                other => other,
            };
            g.shape = match g.shape {
                Shape::Solid(s) => Shape::Solid(move_mesh(s, &f, mirror)),
                Shape::Face(s) => Shape::Face(move_mesh(s, &f, mirror)),
                Shape::Curve3 { points } => Shape::Curve3 {
                    points: points.into_iter().map(&f).collect(),
                },
                other => return Err(Error::Op(format!("3D transform on a {}", kind(&other)))),
            };
            Ok(g)
        })
        .collect()
}

// ------------------------------------------------------------------ 3D helpers

/// The polygons of a region, each with its exact profile: per polygon when the region's edges
/// are straight, else the whole profile on the first polygon and empty ones on the rest.
pub(crate) fn exact_parts(
    shape: MultiPolygon<f64>,
    whole: Option<Profile>,
) -> Vec<(Polygon<f64>, Option<Profile>)> {
    let straight = whole.as_ref().is_some_and(polygonal);
    let part = |(k, poly): (usize, Polygon<f64>)| {
        let exact = match &whole {
            Some(_) if straight => Some(Profile::polygons(&MultiPolygon(vec![poly.clone()]))),
            Some(p) if k == 0 => Some(p.clone()),
            Some(_) => Some(Profile::Union { of: Vec::new() }),
            None => None,
        };
        (poly, exact)
    };
    shape.0.into_iter().enumerate().map(part).collect()
}

/// Does the value hold a solid (anywhere in its lists)?
fn is_solid_operand(v: &Value) -> bool {
    flatten(v).is_ok_and(|g| g.iter().any(|g| matches!(g.shape, Shape::Solid(_))))
}

/// The corners of a mesh box: lowest and highest.
fn mesh_bounds(s: &Solid) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &s.points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// `difference` of solids (proposal 0017): every solid of `a` with every solid of `b` cut
/// away. The result keeps the exact form (a [`Body::Difference`]) and its volume is measured
/// now, so a pair the engine cannot measure is refused here, naming the step. A cutter that
/// does not touch a solid leaves it as it is; a solid with nothing left is dropped.
fn difference_solids(a: &Value, b: &Value) -> Result<Value, Error> {
    let a = flatten(a)?;
    let b = flatten(b)?;
    let all_solids = |g: &[Geometry]| g.iter().all(|g| matches!(g.shape, Shape::Solid(_)));
    if !all_solids(&a) || !all_solids(&b) {
        return Err(Error::Op(
            "difference: 'a' and 'b' must both be regions or both be solids".into(),
        ));
    }
    let mut out = Vec::new();
    for ga in a {
        let Shape::Solid(sa) = &ga.shape else {
            continue;
        };
        let (alo, ahi) = mesh_bounds(sa);
        let touching: Vec<&Geometry> = b
            .iter()
            .filter(|g| {
                let Shape::Solid(sb) = &g.shape else {
                    return false;
                };
                let (lo, hi) = mesh_bounds(sb);
                (0..3).all(|k| lo[k] < ahi[k] - 1e-9 && hi[k] > alo[k] + 1e-9)
            })
            .collect();
        if touching.is_empty() {
            out.push(ga);
            continue;
        }
        let refuse = |why: &str| {
            Error::Op(format!(
                "difference: cannot give the exact result of this solid and cutter: {why}"
            ))
        };
        let Some(Exact::Body { body: from }) = &ga.exact else {
            return Err(refuse("the solid has no exact form"));
        };
        if has_loft_body(from) {
            return Err(refuse(
                "a loft body (proposal 0027) is not cut: it may be used in a union, not as the body of a difference",
            ));
        }
        let mut cutters = Vec::new();
        for g in &touching {
            match &g.exact {
                Some(Exact::Body { body }) if has_loft_body(body) => {
                    return Err(refuse(
                        "a loft body (proposal 0027) is not a cutter: it may be used in a union, not in a difference",
                    ));
                }
                Some(Exact::Body { body }) => cutters.push(body.clone()),
                _ => return Err(refuse("the cutter has no exact form")),
            }
        }
        let body = match from {
            Body::Difference { from, minus } => {
                let mut minus = minus.clone();
                minus.extend(cutters);
                Body::Difference {
                    from: from.clone(),
                    minus,
                }
            }
            other => Body::Difference {
                from: Box::new(other.clone()),
                minus: cutters,
            },
        };
        let volume = match body.exact_volume() {
            Ok(v) => v,
            // Round tubes that cross at right angles are cut exactly too: the volume is an
            // integral to a stated tolerance.
            Err(why) => body
                .tube_volume()
                .map(|m| m.value)
                .ok_or_else(|| refuse(&why))?,
        };
        if volume <= 1e-12 {
            continue;
        }
        // The mesh is for display: the pieces of the solid that are left, with chords for
        // curved cutters.
        let mesh = faceted_difference(&body)
            .or_else(|| match &body {
                Body::Difference { from, minus } => crate::surface_cut::mesh(from, minus),
                _ => None,
            })
            .unwrap_or_else(|| sa.clone());
        out.push(Geometry {
            shape: Shape::Solid(mesh),
            exact: Some(Exact::Body { body }),
            ..ga
        });
    }
    Ok(list_value(out))
}

/// Whether a body is, or contains, a loft body.
fn has_loft_body(b: &Body) -> bool {
    match b {
        Body::Loft { .. }
        | Body::Polyhedron { .. }
        | Body::FlatSolid { .. }
        | Body::SpiralStep { .. } => true,
        Body::Union { of } => of.iter().any(has_loft_body),
        Body::Difference { from, minus } => has_loft_body(from) || minus.iter().any(has_loft_body),
        _ => false,
    }
}

/// The convex pieces of what is left of a difference, as one mesh (the pieces are closed
/// meshes that share no volume); `None` if the body cut from is not straight-edged.
fn faceted_difference(body: &Body) -> Option<Solid> {
    let Body::Difference { from, minus } = body else {
        return None;
    };
    let mut left = crate::convex::from_body(&from.faceted(48))?;
    for m in minus {
        for c in crate::convex::from_body(&m.faceted(48))? {
            left = left.iter().flat_map(|p| p.minus(&c)).collect();
        }
    }
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for piece in &left {
        for t in piece.triangles() {
            let i = points.len();
            points.extend(t);
            faces.push([i, i + 1, i + 2]);
        }
    }
    (!faces.is_empty()).then(|| Solid::new(points, faces))
}

pub(crate) fn extrude(profile: &Value, lo: f64, hi: f64) -> Result<Value, Error> {
    let mut out = Vec::new();
    for g in flatten(profile)? {
        let Shape::Region { plane, shape } = g.shape else {
            return Err(Error::Op(format!(
                "expected a region, got {}",
                kind(&g.shape)
            )));
        };
        let whole = match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        };
        for (poly, exact) in exact_parts(shape, whole) {
            let t = triangulate(&poly)?;
            let mut pts = Vec::with_capacity(2 * t.verts.len());
            for w in [lo, hi] {
                for [u, v] in &t.verts {
                    pts.push(plane.to_3d(*u, *v, w)?);
                }
            }
            let body = exact.and_then(|p| p.extruded(plane, lo, hi));
            let solid = Shape::Solid(Solid::new(pts, prism_faces(&t)));
            out.push(Geometry::new(solid).with_exact(body.map(|body| Exact::Body { body })));
        }
    }
    Ok(list_value(out))
}

/// The exact faces of a profile placed in `plane` (proposal 0033): an area is one face, a union
/// of areas a union of faces. A difference that is not an area with holes is only exact where
/// its edges are straight.
fn exact_face(profile: &Profile, place: &impl Fn([f64; 3]) -> V3, normal: V3) -> Option<Body> {
    let one = |outer: &Loop, holes: &[Loop]| {
        let mut face = Body::Face {
            outer: outer.mapped(place),
            holes: holes.iter().map(|h| h.mapped(place)).collect(),
        };
        // Loops turn counter-clockwise about the plane's normal.
        if face.face_normal().is_some_and(|n| dot(n, normal) < 0.0)
            && let Body::Face { outer, holes } = face
        {
            face = Body::Face {
                outer: outer.reversed(),
                holes: holes.iter().map(Loop::reversed).collect(),
            };
        }
        face
    };
    match profile {
        Profile::Area { outer, holes } => Some(one(outer, holes)),
        Profile::Union { of } => of
            .iter()
            .map(|p| exact_face(p, place, normal))
            .collect::<Option<Vec<_>>>()
            .map(|of| Body::Union { of }),
        Profile::Difference { .. } => {
            let shape = profile.to_polygons()?;
            exact_face(&Profile::polygons(&shape), place, normal)
        }
    }
}

/// `face` (proposal 0033): each region as flat surfaces of no thickness, placed where the
/// region's plane puts it. The normal is the plane's: +z for `xy`, +y for `xz`, +x for `yz`.
fn face(region: &Value) -> Result<Value, Error> {
    let mut out = Vec::new();
    for g in flatten(region)? {
        let Shape::Region { plane, shape } = g.shape else {
            return Err(Error::Op(format!(
                "face: expected a region, got {}",
                kind(&g.shape)
            )));
        };
        let normal = match plane {
            Plane::Xy => [0.0, 0.0, 1.0],
            Plane::Xz => [0.0, 1.0, 0.0],
            Plane::Yz => [1.0, 0.0, 0.0],
            Plane::Profile => {
                return Err(Error::Op(
                    "face: a profile-plane region has no place in 3D".into(),
                ));
            }
        };
        let place = |p: [f64; 3]| plane.to_3d(p[0], p[1], p[2]).unwrap_or(p);
        if shape.0.iter().map(geo::Area::unsigned_area).sum::<f64>() < 1e-12 {
            return Err(Error::Op("face: the region has no area".into()));
        }
        let whole = match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        };
        for (poly, exact) in exact_parts(shape, whole) {
            let t = triangulate(&poly)?;
            let points = t
                .verts
                .iter()
                .map(|[u, v]| plane.to_3d(*u, *v, 0.0))
                .collect::<Result<Vec<_>, _>>()?;
            let mut faces = t.tris.clone();
            // Triangles turn counter-clockwise seen from the side the normal points to.
            let flip = faces.first().is_some_and(|&[a, b, c]| {
                dot(
                    cross(sub(points[b], points[a]), sub(points[c], points[a])),
                    normal,
                ) < 0.0
            });
            if flip {
                faces.iter_mut().for_each(|f| f.swap(1, 2));
            }
            let body = match exact {
                Some(p) => exact_face(&p, &place, normal),
                None => exact_face(
                    &Profile::polygons(&MultiPolygon(vec![poly])),
                    &place,
                    normal,
                ),
            };
            let Some(body) = body else {
                return Err(Error::Op(
                    "face: the region is a difference with curved edges and has no exact outline"
                        .into(),
                ));
            };
            out.push(
                Geometry::new(Shape::Face(Solid { points, faces }))
                    .with_exact(Some(Exact::Body { body })),
            );
        }
    }
    Ok(list_value(out))
}

/// Direction, across and up vectors of a path segment (up is +z unless the segment is nearly
/// vertical, then +x).
fn frame(d: V3) -> (V3, V3, V3) {
    let d = unit(d);
    let up = if d[2].abs() < 0.99 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let across = unit(cross(up, d));
    (d, across, cross(d, across))
}

fn sweep(profile: &Value, path: &[V3], roll: f64, ends: &Ends) -> Result<Value, Error> {
    let mut out = Vec::new();
    let mut polys: Vec<(Polygon<f64>, Option<Profile>)> = Vec::new();
    for g in flatten(profile)? {
        let Shape::Region { shape, .. } = g.shape else {
            return Err(Error::Op(format!(
                "expected a region, got {}",
                kind(&g.shape)
            )));
        };
        let whole = match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        };
        polys.extend(exact_parts(shape, whole));
    }
    let (cr, sr) = (roll.to_radians().cos(), roll.to_radians().sin());
    // Pieces of the path with their directions; zero-length pieces are skipped.
    let pieces: Vec<(V3, V3, f64)> = path
        .windows(2)
        .filter_map(|w| {
            let l = norm(sub(w[1], w[0]));
            (l >= 1e-9).then(|| (w[0], unit(sub(w[1], w[0])), l))
        })
        .collect();
    let path_end: Vec<V3> = path
        .windows(2)
        .filter(|w| norm(sub(w[1], w[0])) >= 1e-9)
        .map(|w| w[1])
        .collect();
    let last = pieces.len().saturating_sub(1);
    for (i, &(p0, d, l)) in pieces.iter().enumerate() {
        let p1 = path_end[i];
        // The cut plane (point and outward normal) at each end of this piece.
        let start = if i == 0 {
            ends.start.plane(p0, scale(d, -1.0), "start")?
        } else {
            let prev = pieces[i - 1].1;
            (p0, bisector(prev, d)?.map(|n| scale(n, -1.0)))
        };
        let end = if i == last {
            ends.end.plane(p1, d, "end")?
        } else {
            (p1, bisector(d, pieces[i + 1].1)?)
        };
        let seg = sub(p1, p0);
        let (d, across, vert) = frame(seg);
        let (a2, v2) = (
            add(scale(across, cr), scale(vert, sr)),
            add(scale(across, -sr), scale(vert, cr)),
        );
        let place = |p: V3| add(p0, add(scale(a2, p[0]), scale(v2, p[1])));
        // A square end is one extrusion; a cut end is an extrusion less cutters.
        let cut = start.1.is_some() || end.1.is_some();
        for (poly, exact) in &polys {
            let t = triangulate(poly)?;
            let base: Vec<V3> = t.verts.iter().map(|[u, v]| place([*u, *v, 0.0])).collect();
            let top: Vec<V3> = base.iter().map(|b| add(*b, scale(d, l))).collect();
            let (base, top) = if cut {
                let (ts, te) = (slides(&base, d, &start), slides(&top, d, &end));
                // Each line of the member must keep some length after both cuts.
                if ts.iter().zip(&te).any(|(s, e)| l + e - s < 1e-9) {
                    return Err(Error::Op(format!(
                        "sweep: the cuts leave no length on piece {} of the path",
                        i + 1
                    )));
                }
                let moved = |pts: &[V3], t: &[f64]| -> Vec<V3> {
                    pts.iter()
                        .zip(t)
                        .map(|(p, t)| add(*p, scale(d, *t)))
                        .collect()
                };
                (moved(&base, &ts), moved(&top, &te))
            } else {
                (base, top)
            };
            let solid = Solid::new([base, top].concat(), prism_faces(&t));
            let exact = exact.as_ref().map(|p| Exact::Body {
                body: if cut {
                    cut_body(p, &t.verts, &place, d, l, (&start, &end))
                } else {
                    p.pulled(&place, seg)
                },
            });
            out.push(Geometry::new(Shape::Solid(solid)).with_exact(exact));
        }
    }
    Ok(list_value(out))
}

/// The exact body of a piece of a sweep with a cut end (proposal 0008): the profile pulled
/// past both cut planes, less one cutter at each cut end. A cutter is the profile projected
/// along the piece onto the cut plane (an ellipse for a round section) and pulled out of the
/// piece, so a round rail keeps its true elliptical faces. `place` puts the profile at the
/// start of the piece, `d` is its unit direction and `l` its length. A cutter may reach past
/// the pulled body; it never touches what is kept.
fn cut_body(
    profile: &Profile,
    verts: &[[f64; 2]],
    place: &impl Fn(V3) -> V3,
    d: V3,
    l: f64,
    (start, end): (&CutPlane, &CutPlane),
) -> Body {
    // A margin for the sampled profile, so the cut planes always clear the pulled body.
    const M: f64 = 0.01;
    let base: Vec<V3> = verts.iter().map(|[u, v]| place([*u, *v, 0.0])).collect();
    let top: Vec<V3> = base.iter().map(|b| add(*b, scale(d, l))).collect();
    let range = |t: Vec<f64>| {
        t.iter()
            .fold([f64::MAX, f64::MIN], |r, x| [r[0].min(*x), r[1].max(*x)])
    };
    let (rs, re) = (range(slides(&base, d, start)), range(slides(&top, d, end)));
    let from_s = if start.1.is_some() { rs[0] - M } else { 0.0 };
    let from_e = l + if end.1.is_some() { re[1] + M } else { 0.0 };
    let shifted = |p: V3| add(place(p), scale(d, from_s));
    let body = profile.pulled(&shifted, scale(d, from_e - from_s));
    // Each cutter: the profile slid to the plane, pulled out of the piece by `sign`.
    let mut minus = Vec::new();
    let mut cutter = |plane: &CutPlane, lift: f64, range: [f64; 2], sign: f64| {
        let Some(n) = plane.1 else { return };
        let at = plane.0;
        let onto = |p: V3| {
            let q = add(place(p), scale(d, lift));
            add(q, scale(d, dot(n, sub(at, q)) / dot(n, d)))
        };
        let len = range[1] - range[0] + M;
        minus.push(profile.pulled(&onto, scale(d, sign * len)));
    };
    cutter(start, 0.0, rs, -1.0);
    cutter(end, l, re, 1.0);
    Body::Difference {
        from: Box::new(body),
        minus,
    }
}

/// How the first or the last end of a swept member is cut (proposal 0008).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum EndCut {
    /// Square to the path.
    #[default]
    Square,
    /// A plumb end: the plane holds the up direction.
    Vertical,
    /// A level end.
    Horizontal,
    /// A plane with this normal, pointing out of the member.
    Plane(V3),
}

/// The cuts at the two ends of a swept member.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ends {
    pub(crate) start: EndCut,
    pub(crate) end: EndCut,
}

/// The plane of a cut: a point on it and its outward normal, `None` where the cut is square.
pub(crate) type CutPlane = (V3, Option<V3>);

impl EndCut {
    /// Read `name` and its normal; `kind` and `normal` are the argument values (missing = square).
    fn read(
        op: Op,
        name: &str,
        kind: Option<&Value>,
        normal: Option<&Value>,
    ) -> Result<Self, Error> {
        match kind {
            None | Some(Value::Null) => Ok(EndCut::Square),
            Some(Value::String(s)) => match s.as_str() {
                "square" => Ok(EndCut::Square),
                "vertical" => Ok(EndCut::Vertical),
                "horizontal" => Ok(EndCut::Horizontal),
                "plane" => {
                    let n = match normal {
                        None | Some(Value::Null) => {
                            return Err(Error::Op(format!(
                                "sweep: '{name}' is plane but '{name}_normal' is missing"
                            )));
                        }
                        Some(v) => p3(op, &format!("{name}_normal"), v)?,
                    };
                    if norm(n) < 1e-12 {
                        return Err(Error::Op(format!("sweep: '{name}_normal' is zero")));
                    }
                    Ok(EndCut::Plane(unit(n)))
                }
                other => Err(Error::Op(format!(
                    "sweep: '{name}' must be square, vertical, horizontal or plane, got {other:?}"
                ))),
            },
            Some(v) => Err(Error::Op(format!(
                "sweep: '{name}' must be text, got {v:?}"
            ))),
        }
    }

    /// The plane of this cut at `p`, where the path leaves the member in direction `out`.
    pub(crate) fn plane(&self, p: V3, out: V3, which: &str) -> Result<CutPlane, Error> {
        let n = match self {
            EndCut::Square => return Ok((p, None)),
            EndCut::Vertical => {
                let h = [out[0], out[1], 0.0];
                if norm(h) < 1e-9 {
                    return Err(Error::Op(format!(
                        "sweep: a vertical {which} cut on a vertical path"
                    )));
                }
                unit(h)
            }
            EndCut::Horizontal => {
                if out[2].abs() < 1e-9 {
                    return Err(Error::Op(format!(
                        "sweep: a horizontal {which} cut on a path with no rise"
                    )));
                }
                [0.0, 0.0, out[2].signum()]
            }
            EndCut::Plane(n) => *n,
        };
        // More than 80 degrees from the direction of the path: the cut runs nearly along it.
        if dot(n, out) < 80f64.to_radians().cos() - 1e-12 {
            return Err(Error::Op(format!(
                "sweep: the {which} cut normal is more than 80 degrees from the path"
            )));
        }
        Ok((p, Some(n)))
    }
}

impl Ends {
    /// Read the cut arguments from the optional arguments after `profile` and `path`:
    /// `roll`, `start_cut`, `end_cut`, `start_cut_normal`, `end_cut_normal`.
    pub(crate) fn read(op: Op, rest: &[Value]) -> Result<Self, Error> {
        let g = |i: usize| rest.get(i);
        Ok(Ends {
            start: EndCut::read(op, "start_cut", g(1), g(3))?,
            end: EndCut::read(op, "end_cut", g(2), g(4))?,
        })
    }
}

/// The normal of the plane through the bend between two pieces, pointing along `a` (out of
/// the piece that arrives): `None` where the pieces run on straight. A bend sharper than 150
/// degrees is refused.
fn bisector(a: V3, b: V3) -> Result<Option<V3>, Error> {
    if norm(cross(a, b)) < 1e-12 && dot(a, b) > 0.0 {
        return Ok(None);
    }
    if dot(a, b) < 150f64.to_radians().cos() {
        return Err(Error::Op(
            "sweep: a bend sharper than 150 degrees between the directions".into(),
        ));
    }
    Ok(Some(unit(add(a, b))))
}

/// How far each point of an end face moves along `d` to reach the cut plane (zero for a
/// square end).
fn slides(pts: &[V3], d: V3, plane: &CutPlane) -> Vec<f64> {
    match plane.1 {
        None => vec![0.0; pts.len()],
        Some(n) => pts
            .iter()
            .map(|&p| dot(n, sub(plane.0, p)) / dot(n, d))
            .collect(),
    }
}

/// A solid through closed 3D sections (proposal 0003): point `i` of each section joins point
/// `i` of the next by two triangles per quad; the first and last sections are capped.
fn loft(sections: &[Vec<V3>]) -> Result<Value, Error> {
    let mut rings: Vec<Vec<V3>> = sections
        .iter()
        .map(|s| {
            let mut s = s.clone();
            if s.len() > 1 && norm(sub(s[0], s[s.len() - 1])) < 1e-9 {
                s.pop();
            }
            s
        })
        .collect();
    let m = rings.first().map_or(0, Vec::len);
    if rings.len() < 2 || m < 3 || rings.iter().any(|r| r.len() != m) {
        return Err(Error::Op(
            "loft: needs at least two sections of the same number of points (three or more)".into(),
        ));
    }
    let centroid = |r: &[V3]| {
        scale(
            r.iter().fold([0.0; 3], |a, p| add(a, *p)),
            1.0 / r.len() as f64,
        )
    };
    // The first section is turned towards the last one.
    let n0 = newell(&rings[0]);
    if norm(n0) < 1e-12 {
        return Err(Error::Op("loft: the first section has no area".into()));
    }
    let travel = sub(centroid(&rings[rings.len() - 1]), centroid(&rings[0]));
    if dot(n0, travel) < 0.0 {
        // The rings run clockwise seen along the loft: reverse them all.
        for r in &mut rings {
            r.reverse();
        }
    }
    let ns = rings.len();
    // The side faces are bilinear patches (proposal 0027). A twisted patch is not flat: cut in
    // two triangles it is only roughly right, and the two triangles of a face and of the face
    // opposite may fall on different diagonals, so that a section through the mesh shows a body
    // much thinner than it is. Each patch is cut into a grid of cells, fine enough for the
    // mesh to stay within about half a millimetre of the surface. Patches that share an edge cut it into the
    // same number of pieces, and so do the caps, so the mesh stays closed.
    const LOFT_PIECES: usize = 24;
    let corners = |k: usize, i: usize| {
        let j = (i + 1) % m;
        [rings[k][i], rings[k][j], rings[k + 1][j], rings[k + 1][i]]
    };
    let mut nu = vec![1usize; m];
    let mut nt = vec![1usize; ns - 1];
    for (k, nt_k) in nt.iter_mut().enumerate() {
        for (i, nu_i) in nu.iter_mut().enumerate() {
            let c = corners(k, i);
            if crate::exact::is_flat(&c, 1e-9) {
                continue;
            }
            // A fixed number of pieces, not one that follows the twist: bodies that share a
            // twisted face (the steps and the soffit of a winder) then mesh it alike, so that
            // their cut areas meet and are one area in a section. A patch twists by `c`, and a
            // cell of this many pieces is `|c| / 4 / 24^2` off the surface: 0.5 mm for a twist
            // of 1.15 m.
            let n = LOFT_PIECES;
            *nu_i = (*nu_i).max(n);
            *nt_k = (*nt_k).max(n);
        }
    }
    let mut points: Vec<V3> = rings.concat();
    let lerp = |a: V3, b: V3, t: f64| add(scale(a, 1.0 - t), scale(b, t));
    let vert = |k: usize, i: usize| k * m + i;
    // The points between two ring vertices on the straight line that joins them.
    let between = |from: usize, to: usize, n: usize, points: &mut Vec<V3>| -> Vec<usize> {
        (1..n)
            .map(|q| {
                points.push(lerp(points[from], points[to], q as f64 / n as f64));
                points.len() - 1
            })
            .collect()
    };
    // `ring_edge[k][i]`: the points inside the edge i of section k; `st_edge[k][j]`: those inside
    // the edge from vertex j of section k to that of section k + 1.
    let mut ring_edge: Vec<Vec<Vec<usize>>> = Vec::new();
    for k in 0..ns {
        ring_edge.push(
            (0..m)
                .map(|i| between(vert(k, i), vert(k, (i + 1) % m), nu[i], &mut points))
                .collect(),
        );
    }
    let mut st_edge: Vec<Vec<Vec<usize>>> = Vec::new();
    for (k, &n) in nt.iter().enumerate() {
        st_edge.push(
            (0..m)
                .map(|j| between(vert(k, j), vert(k + 1, j), n, &mut points))
                .collect(),
        );
    }
    // The ring of a section as point numbers, with the points inside its edges.
    let ring_ids = |k: usize| -> Vec<usize> {
        let mut ids = Vec::new();
        for (i, inner) in ring_edge[k].iter().enumerate() {
            ids.push(vert(k, i));
            ids.extend(inner);
        }
        ids
    };
    let cap = |ids: &[usize], points: &[V3]| -> Result<Vec<[usize; 3]>, Error> {
        let r: Vec<V3> = ids.iter().map(|&i| points[i]).collect();
        // A section with no area (a line, as at the end of a step that meets its soffit) has
        // no cap to triangulate.
        if norm(newell(&r)) < 1e-12 {
            return Ok(Vec::new());
        }
        let n = unit(newell(&r));
        let u = unit(if n[2].abs() < 0.9 {
            cross([0.0, 0.0, 1.0], n)
        } else {
            cross([1.0, 0.0, 0.0], n)
        });
        let v = cross(n, u);
        let flat: Vec<f64> = r.iter().flat_map(|p| [dot(*p, u), dot(*p, v)]).collect();
        let idx = earcutr::earcut(&flat, &[], 2)
            .map_err(|e| Error::Op(format!("loft: cap triangulation failed: {e:?}")))?;
        Ok(idx
            .chunks_exact(3)
            .map(|t| {
                let (a, b, c) = (t[0], t[1], t[2]);
                let cr = cross(sub(r[b], r[a]), sub(r[c], r[a]));
                if dot(cr, n) < 0.0 {
                    [ids[a], ids[c], ids[b]]
                } else {
                    [ids[a], ids[b], ids[c]]
                }
            })
            .collect())
    };
    let mut faces = Vec::new();
    // First cap faces backwards, last cap forwards (rings counter-clockwise along the loft).
    let first = cap(&ring_ids(0), &points)?;
    let n_first = unit(newell(&rings[0]));
    let fwd = dot(n_first, travel) >= 0.0;
    faces.extend(
        first
            .iter()
            .map(|&[a, b, c]| if fwd { [a, c, b] } else { [a, b, c] }),
    );
    let last = cap(&ring_ids(ns - 1), &points)?;
    let n_last = unit(newell(&rings[ns - 1]));
    let lfwd = dot(n_last, travel) >= 0.0;
    faces.extend(
        last.iter()
            .map(|&[a, b, c]| if lfwd { [a, b, c] } else { [a, c, b] }),
    );
    for k in 0..ns - 1 {
        for i in 0..m {
            let j = (i + 1) % m;
            let (nu, nt) = (nu[i], nt[k]);
            let c = corners(k, i);
            // The point of the grid at step `ti` along the sections and `ui` along the ring.
            let mut grid: Vec<Vec<usize>> = vec![vec![0; nu + 1]; nt + 1];
            for ti in 0..=nt {
                for ui in 0..=nu {
                    grid[ti][ui] = if ti == 0 && ui == 0 {
                        vert(k, i)
                    } else if ti == 0 && ui == nu {
                        vert(k, j)
                    } else if ti == nt && ui == 0 {
                        vert(k + 1, i)
                    } else if ti == nt && ui == nu {
                        vert(k + 1, j)
                    } else if ti == 0 {
                        ring_edge[k][i][ui - 1]
                    } else if ti == nt {
                        ring_edge[k + 1][i][ui - 1]
                    } else if ui == 0 {
                        st_edge[k][i][ti - 1]
                    } else if ui == nu {
                        st_edge[k][j][ti - 1]
                    } else {
                        let (t, u) = (ti as f64 / nt as f64, ui as f64 / nu as f64);
                        points.push(lerp(lerp(c[0], c[1], u), lerp(c[3], c[2], u), t));
                        points.len() - 1
                    };
                }
            }
            for ti in 0..nt {
                for ui in 0..nu {
                    let (p, q, r, w) = (
                        grid[ti][ui],
                        grid[ti][ui + 1],
                        grid[ti + 1][ui + 1],
                        grid[ti + 1][ui],
                    );
                    // The diagonal runs from the corner that comes first (by position, to a
                    // nanometre) to the one opposite, so that two bodies that share a face mesh
                    // it alike, however their sections are listed, and their cut areas meet.
                    let key = |i: usize| {
                        let v = points[i];
                        [
                            (v[0] * 1e9).round(),
                            (v[1] * 1e9).round(),
                            (v[2] * 1e9).round(),
                        ]
                    };
                    let first = [p, q, r, w]
                        .into_iter()
                        .min_by(|&a, &b| key(a).partial_cmp(&key(b)).expect("numbers"))
                        .expect("four corners");
                    if first == p || first == r {
                        faces.push([p, q, r]);
                        faces.push([p, r, w]);
                    } else {
                        faces.push([q, r, w]);
                        faces.push([w, p, q]);
                    }
                }
            }
        }
    }
    let body = match prism(&rings) {
        Some(body) => body,
        None => loft_body(&rings)?,
    };
    let exact = Some(Exact::Body { body });
    Ok(list_value(vec![
        Geometry::new(Shape::Solid(Solid::new(points, faces))).with_exact(exact),
    ]))
}

/// The display mesh of a spiral step (proposal 0063): a ring sector with a flat top and a
/// helical underside, in slices of at most 3 degrees. The mesh is for pictures only; the body
/// is exact.
fn spiral_step_mesh(body: &Body) -> Solid {
    let Body::SpiralStep {
        inner,
        outer,
        angle,
        top,
        bottom,
        ..
    } = body
    else {
        return Solid::new(Vec::new(), Vec::new());
    };
    let n = ((angle.abs() / 3.0).ceil() as usize).max(4);
    let mut points: Vec<V3> = Vec::new();
    for i in 0..=n {
        let f = i as f64 / n as f64;
        let zb = bottom[0] + (bottom[1] - bottom[0]) * f;
        for (r, z) in [(*inner, *top), (*outer, *top), (*inner, zb), (*outer, zb)] {
            points.push(crate::exact::spiral_step_point(body, r, f, z).expect("a spiral step"));
        }
    }
    // Per slice: 0 inner top, 1 outer top, 2 inner bottom, 3 outer bottom.
    let v = |i: usize, k: usize| 4 * i + k;
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for i in 0..n {
        let j = i + 1;
        tris.extend([
            [v(i, 0), v(i, 1), v(j, 1)],
            [v(i, 0), v(j, 1), v(j, 0)],
            [v(i, 2), v(j, 3), v(i, 3)],
            [v(i, 2), v(j, 2), v(j, 3)],
            [v(i, 3), v(j, 3), v(j, 1)],
            [v(i, 3), v(j, 1), v(i, 1)],
            [v(j, 2), v(i, 2), v(i, 0)],
            [v(j, 2), v(i, 0), v(j, 0)],
        ]);
    }
    tris.extend([
        [v(0, 2), v(0, 3), v(0, 1)],
        [v(0, 2), v(0, 1), v(0, 0)],
        [v(n, 3), v(n, 2), v(n, 0)],
        [v(n, 3), v(n, 0), v(n, 1)],
    ]);
    if *angle < 0.0 {
        tris.iter_mut().for_each(|t| t.swap(1, 2));
    }
    Solid::new(points, tris)
}

/// The polyhedron of flat faces (proposal 0060): refused, naming the reason and the face,
/// unless the faces are flat, closed and look outwards. The mesh is the faces split into
/// triangles by a fan, for display only.
fn polyhedron(faces: &[Vec<V3>]) -> Result<Value, Error> {
    let faces = crate::exact::polyhedron_check(faces)
        .map_err(|why| Error::Op(format!("polyhedron: {why}")))?;
    let mut points: Vec<V3> = Vec::new();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for f in &faces {
        let at = points.len();
        points.extend(f.iter().copied());
        let flat: Vec<[f64; 2]> = {
            let n = crate::exact::area_vector(f);
            // Drop the axis the normal is longest along.
            let k = (0..3)
                .max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))
                .expect("three axes");
            let sign = if n[k] < 0.0 { -1.0 } else { 1.0 };
            f.iter()
                .map(|p| match k {
                    0 => [p[1] * sign, p[2]],
                    1 => [p[2] * sign, p[0]],
                    _ => [p[0] * sign, p[1]],
                })
                .collect()
        };
        // The face is flat and its loop counter-clockwise in this view, so every triangle
        // looks outwards. The loop keeps its order (it is already counter-clockwise).
        let t = crate::mesh::triangulate(&crate::mesh::polygon(&flat))?;
        for t in t.tris {
            tris.push([at + t[0], at + t[1], at + t[2]]);
        }
    }
    let body = Body::Polyhedron { faces };
    Ok(list_value(vec![
        Geometry::new(Shape::Solid(Solid::new(points, tris)))
            .with_exact(Some(Exact::Body { body })),
    ]))
}

/// The loft body of closed sections (proposal 0027): its caps, the first and last sections,
/// must be flat. The sections are turned so they run counter-clockwise seen along the loft,
/// which is the way the volume is positive.
fn loft_body(rings: &[Vec<V3>]) -> Result<Body, Error> {
    for (name, r) in [("first", &rings[0]), ("last", &rings[rings.len() - 1])] {
        if !crate::exact::is_flat(r, 1e-9) {
            return Err(Error::Op(format!(
                "loft: the {name} section is not flat (within 1e-9 m), so it cannot be a cap of the exact loft body"
            )));
        }
    }
    let mut sections = rings.to_vec();
    if crate::exact::loft_volume(&sections) < 0.0 {
        for r in &mut sections {
            r.reverse();
        }
    }
    Ok(Body::Loft { sections })
}

/// The Newell normal of a ring of points: square to it, its length twice the ring's area.
fn newell(r: &[V3]) -> V3 {
    let mut n = [0.0; 3];
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// The exact solid of a loft between two flat sections whose matching points lie on lines
/// parallel to one direction: the first section pulled along it. Equal sections give one
/// extrusion. Sections in different planes (the two cut ends of a mitred stretch of a round
/// rail, lofted by hand) give the prism pulled past both planes, less one cutter at each end,
/// as a cut sweep does. `None` for any other loft, whose sides may be twisted.
fn prism(rings: &[Vec<V3>]) -> Option<Body> {
    let [first, last] = rings else { return None };
    let direction = sub(last[0], first[0]);
    let len = norm(direction);
    if len < 1e-12 {
        return None;
    }
    let d = scale(direction, 1.0 / len);
    // The extrusion of a flat ring pulled by `by`, the ring turned counter-clockwise about it.
    let pull = |ring: &[V3], by: V3| {
        let mut outer = ring.to_vec();
        if dot(by, newell(ring)) < 0.0 {
            outer.reverse();
        }
        Body::Extrusion {
            outer: Loop::polygon(&outer),
            holes: Vec::new(),
            direction: by,
        }
    };
    let flat = |ring: &[V3]| {
        let n = unit(newell(ring));
        ring.iter().all(|p| dot(sub(*p, ring[0]), n).abs() < 1e-9)
    };
    if !flat(first) || !flat(last) || dot(unit(newell(first)), d).abs() < 1e-9 {
        return None;
    }
    let equal = first
        .iter()
        .zip(last)
        .all(|(a, b)| norm(sub(sub(*b, *a), direction)) < 1e-9);
    if equal {
        return Some(pull(first, direction));
    }
    // How far each point of the last section lies along the pull from its first-section mate.
    // The lines must be parallel to the pull and keep some length.
    let slides: Vec<f64> = first
        .iter()
        .zip(last)
        .map(|(a, b)| dot(sub(*b, *a), d))
        .collect();
    let parallel = first
        .iter()
        .zip(last)
        .zip(&slides)
        .all(|((a, b), t)| norm(sub(sub(*b, *a), scale(d, *t))) < 1e-7 * len.max(1.0));
    let [lo, hi] = slides
        .iter()
        .fold([f64::MAX, f64::MIN], |r, x| [r[0].min(*x), r[1].max(*x)]);
    if !parallel || lo < 1e-9 || dot(unit(newell(last)), d).abs() < 1e-9 {
        return None;
    }
    // A margin so both cut planes clear the pulled body.
    const M: f64 = 0.01;
    let behind: Vec<V3> = first.iter().map(|p| sub(*p, scale(d, M))).collect();
    let body = pull(&behind, scale(d, hi + 2.0 * M));
    Some(Body::Difference {
        from: Box::new(body),
        minus: vec![
            pull(first, scale(d, -2.0 * M)),
            pull(last, scale(d, hi - lo + 2.0 * M)),
        ],
    })
}

fn revolve(
    profile: &Value,
    c: V3,
    k: V3,
    angle: f64,
    segments: f64,
    rise: f64,
) -> Result<Value, Error> {
    if norm(k) < 1e-12 {
        return Err(Error::Op("revolve: 'axis' must not be zero".into()));
    }
    let rot = |p: V3, a: f64, climb: f64| {
        let a = a.to_radians();
        let p = sub(p, c);
        add(
            add(c, scale(k, climb)),
            add(
                add(scale(p, a.cos()), scale(cross(k, p), a.sin())),
                scale(k, dot(k, p) * (1.0 - a.cos())),
            ),
        )
    };
    let steps = ((segments * angle.abs() / 360.0).floor() as usize + 1).max(2);
    let mut out = Vec::new();
    for g in flatten(profile)? {
        let Shape::Region { plane, shape } = g.shape else {
            return Err(Error::Op(format!(
                "expected a region, got {}",
                kind(&g.shape)
            )));
        };
        let whole = match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        };
        for (poly, exact) in exact_parts(shape, whole) {
            let cap = triangulate(&polygon(&ring_ccw(&poly)))?;
            let ring = &cap.verts;
            let m = ring.len();
            let base: Vec<V3> = ring
                .iter()
                .map(|[u, v]| plane.to_3d(*u, *v, 0.0))
                .collect::<Result<_, _>>()?;
            if rise != 0.0 && angle.abs() >= 360.0 - 1e-9 {
                let heights = base.iter().map(|p| dot(sub(*p, c), k));
                let (lo, hi) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| {
                    (l.min(x), h.max(x))
                });
                let pitch = rise.abs() * 360.0 / angle.abs();
                if pitch <= hi - lo + 1e-9 {
                    return Err(Error::Op(format!(
                        "revolve: the profile overlaps itself: the rise of {pitch} m per turn is not more than its height of {} m along the axis",
                        hi - lo
                    )));
                }
            }
            let mut pts = Vec::with_capacity((steps + 1) * m);
            for s in 0..=steps {
                let f = s as f64 / steps as f64;
                for p in &base {
                    pts.push(rot(*p, angle * f, rise * f));
                }
            }
            let mut faces = Vec::new();
            for s in 0..steps {
                for i in 0..m {
                    let (a0, b0) = (s * m + i, s * m + (i + 1) % m);
                    faces.push([a0, b0, b0 + m]);
                    faces.push([a0, b0 + m, a0 + m]);
                }
            }
            let last = steps * m;
            faces.extend(cap.tris.iter().map(|&[a, b, c]| [a, c, b]));
            faces.extend(
                cap.tris
                    .iter()
                    .map(|&[a, b, c]| [a + last, b + last, c + last]),
            );
            let body = exact.and_then(|p| {
                let place = |q: V3| plane.to_3d(q[0], q[1], 0.0).unwrap_or([0.0; 3]);
                p.revolved(&place, c, k, angle, rise)
            });
            out.push(
                Geometry::new(Shape::Solid(Solid::new(pts, faces)))
                    .with_exact(body.map(|body| Exact::Body { body })),
            );
        }
    }
    Ok(list_value(out))
}

/// The exterior ring of a polygon, counter-clockwise, without the closing point.
fn ring_ccw(poly: &Polygon<f64>) -> Vec<[f64; 2]> {
    use geo::orient::{Direction, Orient};
    let p = poly.orient(Direction::Default);
    let mut pts: Vec<[f64; 2]> = p.exterior().coords().map(|c| [c.x, c.y]).collect();
    pts.pop();
    pts
}

/// `falls_solid` (proposal 0064): the body of a roof that falls to drain points and lines.
fn falls_solid_step(a: &[Value], plane: Plane) -> Result<Value, Error> {
    use crate::falls::{Falls, Layer, LayerKind, Low};
    let op = Op::FallsSolid;
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let given = |v: &Value| !matches!(v, Value::Null);
    let outline = points2(op, "outline", arg(0))?;
    let lows = arg(1)
        .as_list()
        .ok_or_else(|| Error::Op("falls_solid: 'lows' must be a list of points and lines".into()))?
        .iter()
        .map(|l| {
            let list = l.as_list().ok_or_else(|| {
                Error::Op(
                    "falls_solid: every low place is a point [x, y] or a line [[x, y], [x, y]]"
                        .into(),
                )
            })?;
            match list.first() {
                Some(Value::List(_)) if list.len() == 2 => Ok(Low::Segment(
                    p2(op, "lows", &list[0])?,
                    p2(op, "lows", &list[1])?,
                )),
                _ => Ok(Low::Point(p2(op, "lows", l)?)),
            }
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let top = num(op, "top", arg(2))?;
    let bottom = given(arg(3))
        .then(|| num(op, "bottom", arg(3)))
        .transpose()?;
    let fall = given(arg(4)).then(|| num(op, "fall", arg(4))).transpose()?;
    let rise = given(arg(5)).then(|| num(op, "rise", arg(5))).transpose()?;
    let holes = if given(arg(6)) {
        arg(6)
            .as_list()
            .ok_or_else(|| Error::Op("falls_solid: 'holes' must be a list of loops".into()))?
            .iter()
            .map(|h| points2(op, "holes", h))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    let layer = if given(arg(7)) {
        let Value::Context(c) = arg(7) else {
            return Err(Error::Op(
                "falls_solid: 'layer' must be {kind, above, thickness}".into(),
            ));
        };
        let get = |k: &str| {
            c.get(k)
                .and_then(Value::as_number)
                .ok_or_else(|| Error::Op(format!("falls_solid: 'layer' needs a number '{k}'")))
        };
        let kind = match c.get("kind") {
            Some(Value::String(s)) if s == "follow" => LayerKind::Follow,
            Some(Value::String(s)) if s == "taper" => LayerKind::Taper,
            Some(Value::String(s)) if s == "level" => LayerKind::Level,
            _ => {
                return Err(Error::Op(
                    "falls_solid: 'layer' needs a 'kind': \"follow\", \"taper\" or \"level\""
                        .into(),
                ));
            }
        };
        Some(Layer {
            kind,
            above: get("above")?,
            thickness: get("thickness")?,
        })
    } else {
        None
    };
    let draw = match arg(8) {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        _ => return Err(Error::Op("falls_solid: 'draw' must be text".into())),
    };
    // A drawing needs no underside: any level below the top will do.
    let bottom = bottom.or(draw.as_ref().map(|_| top - 1.0));
    let lows_given = lows.clone();
    let made = crate::falls::falls_solid(&Falls {
        outline,
        holes,
        lows,
        top,
        bottom,
        fall,
        rise,
        layer,
    })
    .map_err(Error::Op)?;
    if let Some(what) = draw {
        STEP_WARNINGS.with(|w| w.borrow_mut().extend(made.warnings.iter().cloned()));
        let lines = crate::falls::marks(&made.body, &lows_given, &what).map_err(Error::Op)?;
        return Ok(list_value(
            lines
                .into_iter()
                .map(|points| {
                    let curves = points
                        .windows(2)
                        .map(|w| NurbsCurve::line([w[0][0], w[0][1], 0.0], [w[1][0], w[1][1], 0.0]))
                        .filter(|c| c.knots[3] > 1e-12)
                        .collect();
                    Geometry::new(Shape::Curve { plane, points })
                        .with_exact(exact_curves(plane, curves))
                })
                .collect(),
        ));
    }
    STEP_WARNINGS.with(|w| w.borrow_mut().extend(made.warnings.iter().cloned()));
    let solid = flat_mesh(&made.body)?;
    Ok(list_value(vec![
        Geometry::new(Shape::Solid(solid)).with_exact(Some(Exact::Body { body: made.body })),
    ]))
}

/// A triangle mesh of the faces of a flat-faced solid (for pictures; the body is the exact one).
fn flat_mesh(body: &Body) -> Result<Solid, Error> {
    let bodies: Vec<&Body> = match body {
        Body::Union { of } => of.iter().collect(),
        b => vec![b],
    };
    let mut points: Vec<V3> = Vec::new();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for b in bodies {
        let Body::FlatSolid { faces } = b else {
            continue;
        };
        for f in faces {
            let n = crate::exact::area_vector(&f.outer);
            let k = (0..3)
                .max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))
                .expect("three axes");
            let sign = if n[k] < 0.0 { -1.0 } else { 1.0 };
            let flat = |p: &V3| -> [f64; 2] {
                match k {
                    0 => [p[1] * sign, p[2]],
                    1 => [p[2] * sign, p[0]],
                    _ => [p[0] * sign, p[1]],
                }
            };
            let ring = |l: &Vec<V3>| {
                LineString::new(
                    l.iter()
                        .map(|p| {
                            let q = flat(p);
                            Coord { x: q[0], y: q[1] }
                        })
                        .collect(),
                )
            };
            let poly = Polygon::new(ring(&f.outer), f.inner.iter().map(ring).collect());
            let t = triangulate(&poly)?;
            let at = points.len();
            // The triangulation's own vertices are in the projected plane: lift them back by
            // the face's plane (n · p = d).
            let d = dot(n, f.outer[0]);
            for v in &t.verts {
                let (u, w) = (v[0] * sign, v[1]);
                let p = match k {
                    0 => [(d - n[1] * u - n[2] * w) / n[0], u, w],
                    1 => [w, (d - n[2] * u - n[0] * w) / n[1], u],
                    _ => [u, w, (d - n[0] * u - n[1] * w) / n[2]],
                };
                points.push(p);
            }
            for tri in t.tris {
                tris.push([at + tri[0], at + tri[1], at + tri[2]]);
            }
        }
    }
    Ok(Solid::new(points, tris))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opo_feel::Value as V;

    fn n(x: f64) -> V {
        V::Number(x)
    }
    fn pt(c: &[f64]) -> V {
        point(c)
    }
    fn volume(v: &V) -> f64 {
        flatten(v)
            .unwrap()
            .iter()
            .filter_map(|g| g.solid().map(Solid::volume))
            .sum()
    }
    fn area(v: &V) -> f64 {
        use geo::Area;
        regions(v)
            .unwrap()
            .iter()
            .map(|(_, s)| s.unsigned_area())
            .sum()
    }

    #[test]
    fn box_volume() {
        let b = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.0, 0.0, 0.0]), pt(&[2.0, 3.0, 4.0])],
        )
        .unwrap();
        assert!((volume(&b) - 24.0).abs() < 1e-12);
    }

    #[test]
    fn extrude_in_each_plane_is_positive() {
        for plane in [Plane::Xy, Plane::Xz, Plane::Yz] {
            let r = apply(Op::Rectangle, plane, &[pt(&[0.0, 0.0]), pt(&[1.0, 2.0])]).unwrap();
            let s = apply(Op::Extrude, plane, &[r, n(0.0), n(0.5)]).unwrap();
            assert!((volume(&s) - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn difference_and_union() {
        let a = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), pt(&[4.0, 4.0])],
        )
        .unwrap();
        let b = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[1.0, 1.0]), pt(&[2.0, 2.0])],
        )
        .unwrap();
        let d = apply(Op::Difference, Plane::Xy, &[a.clone(), b.clone()]).unwrap();
        assert!((area(&d) - 15.0).abs() < 1e-9);
        let c = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[3.0, 0.0]), pt(&[6.0, 1.0])],
        )
        .unwrap();
        let u = apply(Op::Union, Plane::Xy, &[V::List(vec![a, c])]).unwrap();
        assert!((area(&u) - 18.0).abs() < 1e-9);
        let e = apply(Op::Extrude, Plane::Xy, &[d, n(0.0), n(1.0)]).unwrap();
        assert!((volume(&e) - 15.0).abs() < 1e-9);
    }

    #[test]
    fn band_with_a_corner_is_mitred() {
        let path = V::List(vec![pt(&[0.0, 0.0]), pt(&[4.0, 0.0]), pt(&[4.0, 3.0])]);
        let b = apply(Op::Band, Plane::Xy, &[path, n(0.1), n(-0.1)]).unwrap();
        // Centre-line length 7 × width 0.2; the mitred corner adds nothing net.
        assert!((area(&b) - 1.4).abs() < 1e-9, "area {}", area(&b));
    }

    #[test]
    fn offset_and_bounds_of_a_round_arch_make_a_frame_of_equal_width() {
        let arch = V::from_json(&serde_json::json!({
            "start": [0, 0],
            "segments": [
                {"line": {"to": [1.2, 0]}},
                {"line": {"to": [1.2, 1.0]}},
                {"arc": {"through": [0.6, 1.6], "to": [0, 1.0]}}
            ],
            "closed": true
        }));
        let bx = apply(Op::Bounds, Plane::Xy, std::slice::from_ref(&arch)).unwrap();
        let V::Context(c) = &bx else { panic!("{bx:?}") };
        let size = c["size"].as_list().unwrap();
        assert!((size[0].as_number().unwrap() - 1.2).abs() < 1e-9);
        assert!((size[1].as_number().unwrap() - 1.6).abs() < 1e-9);
        let inner = apply(Op::Offset, Plane::Xy, &[arch.clone(), n(-0.07), V::Null]).unwrap();
        let hole = apply(Op::Region, Plane::Xy, std::slice::from_ref(&arch)).unwrap();
        let glass = apply(Op::Region, Plane::Xy, &[inner]).unwrap();
        // Frame = hole minus glass: 1.765487 − 1.427037 m².
        let frame = apply(Op::Difference, Plane::Xy, &[hole, glass]).unwrap();
        assert!(
            (area(&frame) - (1.765_487 - 1.427_037)).abs() < 1e-4,
            "{}",
            area(&frame)
        );
        // A spline is refused, naming the operation.
        let spline = V::from_json(&serde_json::json!({
            "start": [0, 0],
            "segments": [{"spline": {"controls": [[1, 1], [2, 1]], "to": [3, 0]}}],
            "closed": true
        }));
        let e = apply(Op::Offset, Plane::Xy, &[spline, n(0.1), V::Null]).unwrap_err();
        assert!(e.to_string().contains("offset"), "{e}");
        let e = apply(Op::Bounds, Plane::Xy, &[V::List(vec![])]).unwrap_err();
        assert!(e.to_string().contains("bounds"), "{e}");
    }

    #[test]
    fn offset_of_a_region_moves_its_holes_so_it_grows() {
        let sq = |a: f64, b: f64| V::List(vec![pt(&[a, a]), pt(&[b, a]), pt(&[b, b]), pt(&[a, b])]);
        let outer = apply(Op::Region, Plane::Xy, &[sq(0.0, 4.0)]).unwrap();
        let hole = apply(Op::Region, Plane::Xy, &[sq(1.0, 3.0)]).unwrap();
        let ring = apply(Op::Difference, Plane::Xy, &[outer, hole]).unwrap();
        assert!((area(&ring) - 12.0).abs() < 1e-9);
        let grown = apply(Op::Offset, Plane::Xy, &[ring.clone(), n(0.25), V::Null]).unwrap();
        // Outer 4.5 × 4.5, hole 1.5 × 1.5.
        assert!((area(&grown) - 18.0).abs() < 1e-9, "{}", area(&grown));
        let shrunk = apply(Op::Offset, Plane::Xy, &[ring, n(-0.25), V::Null]).unwrap();
        assert!((area(&shrunk) - (3.5 * 3.5 - 2.5 * 2.5)).abs() < 1e-9);
        let bx = apply(Op::Bounds, Plane::Xy, &[shrunk]).unwrap();
        let V::Context(c) = &bx else { panic!() };
        assert!((c["size"].as_list().unwrap()[0].as_number().unwrap() - 3.5).abs() < 1e-9);
        // A circle region.
        let disc = apply(Op::Circle, Plane::Xy, &[pt(&[0.5, 0.5]), n(0.5), V::Null]).unwrap();
        let inner = apply(Op::Offset, Plane::Xy, &[disc, n(-0.07), V::Null]).unwrap();
        assert!((area(&inner) - 0.580_880).abs() < 1e-3, "{}", area(&inner));
    }

    #[test]
    fn band_on_a_zero_length_path_is_empty() {
        let path = V::List(vec![pt(&[1.0, 1.0]), pt(&[1.0, 1.0])]);
        let b = apply(Op::Band, Plane::Xy, &[path, n(0.1), n(-0.1)]).unwrap();
        assert_eq!(area(&b), 0.0);
    }

    #[test]
    fn text_shows_whole_numbers_without_decimals() {
        assert_eq!(display(&n(7.0)), "7");
        assert_eq!(display(&n(2.5)), "2.5");
        assert_eq!(display(&V::String("UP".into())), "UP");
    }

    /// The sections of `n` winders (proposal 0027), in the order the recipe writes them: a
    /// vertical rectangle `h` deep from the axis out to `l`, turned `turn` degrees and raised
    /// `rise` at each section.
    fn winder_sections(n: usize, l: f64, turn: f64, rise: f64, h: f64) -> V {
        V::List(
            (0..=n)
                .map(|k| {
                    let (s, c) = (turn * k as f64).to_radians().sin_cos();
                    let z = rise * k as f64;
                    V::List(vec![
                        pt(&[0.0, 0.0, z]),
                        pt(&[l * c, l * s, z]),
                        pt(&[l * c, l * s, z + h]),
                        pt(&[0.0, 0.0, z + h]),
                    ])
                })
                .collect(),
        )
    }

    fn body_of(v: &V) -> Body {
        match &flatten(v).unwrap()[0].exact {
            Some(Exact::Body { body }) => body.clone(),
            other => panic!("an exact solid, got {other:?}"),
        }
    }

    #[test]
    fn a_twisted_loft_is_an_exact_loft_body_with_its_closed_form_volume() {
        // Each wedge is a plan triangle (0.5 l^2 sin turn) times the depth, whatever the rise.
        for (n, rise) in [(1, 0.2), (2, 0.2), (3, 0.5), (2, 0.0)] {
            let s = apply(
                Op::Loft,
                Plane::Xy,
                &[winder_sections(n, 1.5, 40.0, rise, 0.3)],
            )
            .unwrap();
            let want = n as f64 * 0.5 * 0.3 * 1.5 * 1.5 * 40.0_f64.to_radians().sin();
            let body = body_of(&s);
            assert!(matches!(body, Body::Loft { .. }), "{body:?}");
            assert!(
                (body.volume() - want).abs() < 1e-12,
                "{n}: {}",
                body.volume()
            );
            // Its exact volume does not depend on the way the sections are listed.
            let Body::Loft { sections } = &body else {
                unreachable!()
            };
            let back = Body::Loft {
                sections: sections
                    .iter()
                    .rev()
                    .map(|r| r.iter().rev().copied().collect())
                    .collect(),
            };
            assert!((back.volume().abs() - want).abs() < 1e-12);
        }
    }

    /// The volume of a mesh found by cutting it into slices square to `axis` (the areas the
    /// sections of drawings are made of), to compare with the exact volume of the body.
    fn sliced_volume(solid: &Solid, axis: usize) -> f64 {
        use geo::Area;
        let swap = |p: &[f64; 3]| match axis {
            0 => [p[1], p[2], p[0]],
            1 => [p[2], p[0], p[1]],
            _ => *p,
        };
        let turned = Solid {
            points: solid.points.iter().map(swap).collect(),
            faces: solid.faces.clone(),
        };
        let lo = turned.points.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
        let hi = turned.points.iter().map(|p| p[2]).fold(f64::MIN, f64::max);
        let n = 400;
        let dz = (hi - lo) / n as f64;
        (0..n)
            .map(|i| {
                crate::derive::section(&turned, lo + dz * (i as f64 + 0.5)).unsigned_area() * dz
            })
            .sum()
    }

    #[test]
    fn a_section_through_a_curved_or_twisted_body_is_as_solid_as_the_body() {
        // The cut area, added up over slices in each direction, is the volume of the exact
        // body: a section never shows solid material as empty. A winder soffit once came out as
        // two thin slivers, because the two triangles of each twisted face lay on different
        // diagonals above and below.
        let raw = |sections: &[[[f64; 3]; 4]]| {
            V::List(
                sections
                    .iter()
                    .map(|r| V::List(r.iter().map(|p| pt(p)).collect()))
                    .collect(),
            )
        };
        // The soffit of a winder (from the library's winder stair), thick 0.167 m.
        let t = 0.1670526;
        let soffit: Vec<[[f64; 3]; 4]> = [
            ([1.95, 0.45], [1.95, -0.45], 0.8823529411764707),
            ([1.95, 0.45], [2.55, -0.45], 1.0588235294117647),
            ([1.95, 0.45], [2.85, -0.15], 1.2352941176470589),
            ([1.95, 0.45], [2.85, 0.45], 1.411764705882353),
        ]
        .iter()
        .map(|&(a, b, z)| {
            [
                [a[0], a[1], z],
                [b[0], b[1], z],
                [b[0], b[1], z - t],
                [a[0], a[1], z - t],
            ]
        })
        .collect();
        let mut bodies = vec![
            apply(Op::Loft, Plane::Xy, &[raw(&soffit)]).unwrap(),
            apply(
                Op::Loft,
                Plane::Xy,
                &[winder_sections(3, 1.5, 40.0, 0.5, 0.3)],
            )
            .unwrap(),
        ];
        let r = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[2.5, 0.0]), pt(&[3.5, 0.15])],
        )
        .unwrap();
        bodies.push(apply(Op::Revolve, Plane::Xy, &revolve_args(r, 90.0, Some(3.0))).unwrap());
        for (b, body) in bodies.iter().enumerate() {
            let want = exact_volume(body);
            let solid = flatten(body).unwrap()[0].solid().unwrap().clone();
            for axis in 0..3 {
                let got = sliced_volume(&solid, axis);
                assert!(
                    (got - want).abs() < 0.01 * want,
                    "body {b}, slices square to axis {axis}: {got} against {want}"
                );
            }
        }
    }

    #[test]
    fn two_bodies_that_share_a_twisted_face_leave_no_gap_between_their_cuts() {
        // A winder's steps rest on its soffit and share its twisted faces. Each body meshed the
        // face on the diagonal that its own corner order gave, so the cuts of the two left thin
        // gaps (seen as a line between them). The diagonal is now the same for both.
        use geo::Area;
        let raw = |sections: &[[[f64; 3]; 4]]| {
            V::List(
                sections
                    .iter()
                    .map(|r| V::List(r.iter().map(|p| pt(p)).collect()))
                    .collect(),
            )
        };
        let rows = |dz: f64, flip: bool| -> Vec<[[f64; 3]; 4]> {
            let mut v: Vec<[[f64; 3]; 4]> = [
                ([1.95, 0.45], [1.95, -0.45], 0.88),
                ([1.95, 0.45], [2.55, -0.45], 1.06),
                ([1.95, 0.45], [2.85, -0.15], 1.24),
                ([1.95, 0.45], [2.85, 0.45], 1.41),
            ]
            .iter()
            .map(|&(a, b, z)| {
                let z = z + dz;
                [
                    [a[0], a[1], z],
                    [b[0], b[1], z],
                    [b[0], b[1], z - 0.17],
                    [a[0], a[1], z - 0.17],
                ]
            })
            .collect();
            if flip {
                v.reverse();
                for r in &mut v {
                    r.reverse();
                }
            }
            v
        };
        let upper = apply(Op::Loft, Plane::Xy, &[raw(&rows(0.0, false))]).unwrap();
        let lower = apply(Op::Loft, Plane::Xy, &[raw(&rows(-0.17, true))]).unwrap();
        let a = flatten(&upper).unwrap()[0].solid().unwrap().clone();
        let b = flatten(&lower).unwrap()[0].solid().unwrap().clone();
        for h in [0.9, 1.0, 1.1, 1.2] {
            let (sa, sb) = (crate::derive::section(&a, h), crate::derive::section(&b, h));
            let both = crate::cuts::union_welded([&sa, &sb]);
            let holes: usize = both.0.iter().map(|p| p.interiors().len()).sum();
            assert_eq!(holes, 0, "a gap between the two cuts at {h}");
            assert!(
                (both.unsigned_area() - sa.unsigned_area() - sb.unsigned_area()).abs() < 1e-6,
                "the cuts at {h} overlap or leave a gap"
            );
        }
    }

    #[test]
    fn a_loft_body_has_planar_and_twisted_faces() {
        use crate::exact::{LoftFace, loft_faces};
        let s = apply(
            Op::Loft,
            Plane::Xy,
            &[winder_sections(2, 1.2, 30.0, 0.2, 0.25)],
        )
        .unwrap();
        let Body::Loft { sections } = body_of(&s) else {
            panic!("a loft body")
        };
        let faces = loft_faces(&sections);
        let twisted = faces
            .iter()
            .filter(|f| matches!(f, LoftFace::Patch { planar: false, .. }))
            .count();
        assert_eq!((faces.len(), twisted), (10, 4));
    }

    #[test]
    fn a_step_over_a_twisted_soffit_is_a_loft_body_that_ends_on_a_line() {
        // A winder step of 0.2 m rise on a wedge of 1 m at 30 degrees: from a vertical
        // rectangle on the first winder line, rising 0.2 m, to the line of the next one,
        // where the top and the soffit meet (the last section is a line, flat and with no area).
        let (s, c) = 30.0_f64.to_radians().sin_cos();
        // (A section must not end on its first point, which would be taken as a closing point.)
        let first = V::List(vec![
            pt(&[1.0, 0.0, 0.0]),
            pt(&[1.0, 0.0, 0.2]),
            pt(&[0.0, 0.0, 0.2]),
            pt(&[0.0, 0.0, 0.0]),
        ]);
        let last = V::List(vec![
            pt(&[c, s, 0.2]),
            pt(&[c, s, 0.2]),
            pt(&[0.0, 0.0, 0.2]),
            pt(&[0.0, 0.0, 0.2]),
        ]);
        let g = apply(Op::Loft, Plane::Xy, &[V::List(vec![first, last])]).unwrap();
        let body = body_of(&g);
        // The wedge in plan (0.5 x 1 x 1 x sin 30 = 0.25 m2) between the soffit, which rises
        // linearly with the turn, and the tread at 0.2 m: the mean depth is 0.1 m.
        assert!(matches!(body, Body::Loft { .. }));
        assert!(
            (body.volume() - 0.25 * 0.1).abs() < 1e-12,
            "{}",
            body.volume()
        );
        assert!(volume(&g).is_finite());
    }

    #[test]
    fn a_loft_whose_caps_are_not_flat_is_refused() {
        let mut sections = winder_sections(2, 1.0, 30.0, 0.2, 0.25);
        // Move one corner of the last section out of its plane.
        let V::List(list) = &mut sections else {
            unreachable!()
        };
        let V::List(last) = &mut list[2] else {
            unreachable!()
        };
        last[2] = pt(&[0.5 + 0.8660254 * 1.0, 0.5 * 1.0, 0.65]);
        let e = apply(Op::Loft, Plane::Xy, &[sections.clone()])
            .unwrap_err()
            .to_string();
        assert!(e.contains("last section is not flat"), "{e}");
        // The same corner in a middle section is fine: only the caps must be flat.
        let V::List(list) = &mut sections else {
            unreachable!()
        };
        list.swap(1, 2);
        assert!(apply(Op::Loft, Plane::Xy, &[sections]).is_ok());
    }

    #[test]
    fn a_loft_body_is_not_cut_and_does_not_cut() {
        let s = apply(
            Op::Loft,
            Plane::Xy,
            &[winder_sections(2, 1.2, 30.0, 0.2, 0.25)],
        )
        .unwrap();
        let b = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.1, 0.01, 0.01]), pt(&[0.4, 0.2, 0.1])],
        )
        .unwrap();
        for e in [cut(&s, &b), cut(&b, &s)] {
            let e = e.unwrap_err().to_string();
            assert!(e.contains("difference") && e.contains("loft body"), "{e}");
        }
        // A cutter that does not touch it leaves it as it is.
        let far = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[5.0, 5.0, 5.0]), pt(&[6.0, 6.0, 6.0])],
        )
        .unwrap();
        assert!(cut(&s, &far).is_ok());
    }

    #[test]
    fn loft_through_sections() {
        let sq = |dx: f64, z: f64| {
            V::List(
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
                    .iter()
                    .map(|[x, y]| pt(&[x + dx, *y, z]))
                    .collect(),
            )
        };
        // An oblique prism: volume 1 whatever the triangulation.
        let s = apply(
            Op::Loft,
            Plane::Xy,
            &[V::List(vec![sq(0.0, 0.0), sq(0.5, 1.0)])],
        )
        .unwrap();
        assert!((volume(&s) - 1.0).abs() < 1e-9, "{}", volume(&s));
        // Its sections are equal, so it is one pulled along the line between them.
        let g = flatten(&s).unwrap();
        let Some(Exact::Body {
            body: Body::Extrusion { direction, .. },
        }) = &g[0].exact
        else {
            panic!("no extrusion")
        };
        assert_eq!(*direction, [0.5, 0.0, 1.0]);
        // A clockwise first section gives the same solid, its loop turned counter-clockwise.
        let back = |z: f64| {
            let mut r = sq(z / 2.0, z).as_list().unwrap().to_vec();
            r.reverse();
            V::List(r)
        };
        let s = apply(Op::Loft, Plane::Xy, &[V::List(vec![back(0.0), back(1.0)])]).unwrap();
        let g = flatten(&s).unwrap();
        let Some(Exact::Body {
            body: Body::Extrusion { outer, .. },
        }) = &g[0].exact
        else {
            panic!("no extrusion")
        };
        let p: Vec<_> = outer.0.iter().map(|c| c.points[0]).collect();
        let area2: f64 = (0..p.len())
            .map(|i| p[i][0] * p[(i + 1) % p.len()][1] - p[(i + 1) % p.len()][0] * p[i][1])
            .sum();
        assert!(area2 > 0.0);
        // Three sections, the middle one shifted; clockwise rings and a closing point work too.
        let mut cw = sq(0.0, 2.0).as_list().unwrap().to_vec();
        cw.reverse();
        let rev = |v: V| {
            let mut l = v.as_list().unwrap().to_vec();
            l.reverse();
            l.push(l[0].clone());
            V::List(l)
        };
        let s = apply(
            Op::Loft,
            Plane::Xy,
            &[V::List(vec![
                rev(sq(0.0, 0.0)),
                rev(sq(0.3, 1.0)),
                V::List(cw),
            ])],
        )
        .unwrap();
        assert!((volume(&s) - 2.0).abs() < 1e-9, "{}", volume(&s));
        // Three flat sections: an exact loft body of the same volume (proposal 0027).
        let body = body_of(&s);
        assert!(matches!(body, Body::Loft { .. }), "{body:?}");
        assert!((body.volume() - 2.0).abs() < 1e-9, "{}", body.volume());
        assert!(apply(Op::Loft, Plane::Xy, &[V::List(vec![sq(0.0, 0.0)])]).is_err());
    }

    /// The sloped slab of the issue (proposal 0017): 6 m wide, 3.464102 m deep in plan,
    /// rising 30 degrees along +y, 0.3 m thick square to the slope, boundary on the top face;
    /// the bottom section is the top one moved by `by`.
    fn sloped_slab(by: [f64; 3]) -> V {
        let d = 4.0 * 30f64.to_radians().cos();
        let top = |dz: f64, dy: f64| {
            V::List(
                [[0.0, 0.0], [6.0, 0.0], [6.0, d], [0.0, d]]
                    .iter()
                    .map(|p| pt(&[p[0], p[1] + dy, 30f64.to_radians().tan() * p[1] + dz]))
                    .collect(),
            )
        };
        apply(
            Op::Loft,
            Plane::Xy,
            &[V::List(vec![top(0.0, 0.0), top(by[2], by[1])])],
        )
        .unwrap()
    }
    fn plumb() -> V {
        sloped_slab([0.0, 0.0, -0.3 / 30f64.to_radians().cos()])
    }
    fn vertical_hole(x: f64, y: f64, w: f64, h: f64) -> V {
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[x, y]), pt(&[x + w, y + h])],
        )
        .unwrap();
        apply(Op::Extrude, Plane::Xy, &[r, n(-5.0), n(5.0)]).unwrap()
    }
    fn exact_volume(v: &V) -> f64 {
        flatten(v)
            .unwrap()
            .iter()
            .map(|g| match &g.exact {
                Some(Exact::Body { body }) => body.exact_volume().unwrap(),
                _ => panic!("no exact body"),
            })
            .sum()
    }
    fn cut(a: &V, b: &V) -> Result<V, Error> {
        apply(Op::Difference, Plane::Xy, &[a.clone(), b.clone()])
    }

    #[test]
    fn the_bore_of_a_round_tee_is_cut_exactly() {
        // A run and a branch of round bars, and the bore of each: cut one from the other (opo-rs
        // round tees). The step is no longer refused, and the volume is the measured one.
        let bar = |s: [f64; 3], e: [f64; 3], r: f64| {
            apply(Op::Cylinder, Plane::Xy, &[pt(&s), pt(&e), Value::Number(r)]).unwrap()
        };
        let outer = apply(
            Op::Union,
            Plane::Xy,
            &[V::List(vec![
                bar([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05),
                bar([0.2, 0.0, 0.0], [0.2, 0.3, 0.0], 0.03),
            ])],
        )
        .unwrap();
        let bore = apply(
            Op::Union,
            Plane::Xy,
            &[V::List(vec![
                bar([-0.01, 0.0, 0.0], [0.41, 0.0, 0.0], 0.045),
                bar([0.2, 0.0, 0.0], [0.2, 0.31, 0.0], 0.025),
            ])],
        )
        .unwrap();
        let tee = cut(&outer, &bore).expect("round tubes crossing at right angles are cut");
        // The list holds each bar cut by the bore; the wall they share is counted once.
        let g = flatten(&tee).unwrap();
        let bodies: Vec<&crate::exact::Body> = g
            .iter()
            .map(|g| match &g.exact {
                Some(Exact::Body { body }) => body,
                _ => panic!("no exact body"),
            })
            .collect();
        let shares = crate::exact::union_shares(&bodies).expect("measured");
        let whole: f64 = shares.iter().sum();
        // Worked by hand (the integral of the crossing over the height): 8.0620103e-4 m3.
        assert!((whole - 8.0620103e-4).abs() < 1e-11, "{whole}");
        let plain: f64 = bodies.iter().map(|b| b.volume()).sum();
        assert!(plain > whole, "{plain} {whole}");
        // A bar that is not square to the others is still refused, with the reason.
        let slanted = bar([0.1, 0.0, 0.0], [0.3, 0.2, 0.0], 0.01);
        let e = cut(&outer, &slanted).unwrap_err().to_string();
        assert!(e.contains("difference"), "{e}");
    }

    #[test]
    fn a_hole_cut_straight_down_through_a_sloped_slab() {
        // Proposal 0017: the hole of 1 x 1 m in plan takes out 1 x 0.3 / cos 30.
        assert!((exact_volume(&plumb()) - 7.2).abs() < 1e-6);
        let r = cut(&plumb(), &vertical_hole(2.5, 1.0, 1.0, 1.0)).unwrap();
        assert!(
            (exact_volume(&r) - 6.853590).abs() < 1e-6,
            "{}",
            exact_volume(&r)
        );
        // The mesh agrees with the exact result.
        assert!((volume(&r) - 6.853590).abs() < 1e-6, "{}", volume(&r));
        // Square edges, the same hole far from the edges.
        let sq = sloped_slab([0.0, 0.3 * 0.5, -0.3 * 30f64.to_radians().cos()]);
        let r = cut(&sq, &vertical_hole(2.5, 1.0, 1.0, 1.0)).unwrap();
        assert!((exact_volume(&r) - 6.853590).abs() < 1e-6);
    }

    #[test]
    fn a_hole_near_a_square_low_edge_cuts_only_a_wedge_there() {
        let sq = sloped_slab([0.0, 0.3 * 0.5, -0.3 * 30f64.to_radians().cos()]);
        let r = cut(&sq, &vertical_hole(2.5, 0.1, 1.0, 1.0)).unwrap();
        let removed = 7.2 - exact_volume(&r);
        assert!((removed - 0.343523).abs() < 1e-6, "{removed}");
        assert!((volume(&r) - exact_volume(&r)).abs() < 1e-6);
    }

    /// The wedge of a level low edge: a triangle prism along x.
    fn wedge() -> V {
        let t = |x: f64| {
            V::List(vec![
                pt(&[x, 0.0, 0.0]),
                pt(&[x, 0.0, -0.3 / 30f64.to_radians().cos()]),
                pt(&[x, 0.3 / 30f64.to_radians().sin(), 0.0]),
            ])
        };
        apply(Op::Loft, Plane::Xy, &[V::List(vec![t(0.0), t(6.0)])]).unwrap()
    }

    #[test]
    fn a_level_low_edge_and_a_hole_near_it() {
        let level = cut(&plumb(), &wedge()).unwrap();
        assert!(
            (exact_volume(&level) - 6.576462).abs() < 1e-6,
            "{}",
            exact_volume(&level)
        );
        let r = cut(&level, &vertical_hole(2.5, 0.1, 1.0, 1.0)).unwrap();
        let removed = exact_volume(&level) - exact_volume(&r);
        assert!((removed - 0.274241).abs() < 1e-6, "{removed}");
        assert_eq!(flatten(&r).unwrap().len(), 1);
    }

    #[test]
    fn a_round_hole_takes_out_its_section_times_thickness_over_cosine() {
        let c = apply(Op::Circle, Plane::Xy, &[pt(&[3.0, 1.5]), n(0.4), n(32.0)]).unwrap();
        let cutter = apply(Op::Extrude, Plane::Xy, &[c, n(-5.0), n(5.0)]).unwrap();
        let r = cut(&plumb(), &cutter).unwrap();
        let want = 7.2 - std::f64::consts::PI * 0.16 * 0.3 / 30f64.to_radians().cos();
        assert!(
            (exact_volume(&r) - want).abs() < 1e-9,
            "{}",
            exact_volume(&r)
        );
    }

    #[test]
    fn solids_that_do_not_touch_or_leave_nothing() {
        let b = |lo: f64, hi: f64| {
            apply(Op::Box, Plane::Xy, &[pt(&[lo, lo, lo]), pt(&[hi, hi, hi])]).unwrap()
        };
        let r = cut(&b(0.0, 1.0), &b(5.0, 6.0)).unwrap();
        assert!((volume(&r) - 1.0).abs() < 1e-12);
        let r = cut(&b(0.0, 1.0), &b(-1.0, 2.0)).unwrap();
        assert!(flatten(&r).unwrap().is_empty());
        // A list for `a` gives a list, each solid cut in turn.
        let two = V::List(vec![b(0.0, 1.0), b(0.5, 1.5)]);
        let r = cut(&two, &b(0.0, 0.5)).unwrap();
        assert_eq!(flatten(&r).unwrap().len(), 2);
    }

    #[test]
    fn a_region_and_a_solid_are_refused() {
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), pt(&[1.0, 1.0])],
        )
        .unwrap();
        let s = apply(Op::Box, Plane::Xy, &[pt(&[0.0; 3]), pt(&[1.0; 3])]).unwrap();
        assert!(cut(&r, &s).is_err());
        assert!(cut(&s, &r).is_err());
    }

    #[test]
    fn a_pair_the_engine_cannot_measure_is_refused() {
        // A loft through three different sections has no exact form.
        let sq = |s: f64, z: f64| {
            V::List(vec![
                pt(&[0.0, 0.0, z]),
                pt(&[s, 0.0, z]),
                pt(&[s, s, z]),
                pt(&[0.0, s, z]),
            ])
        };
        let odd = apply(
            Op::Loft,
            Plane::Xy,
            &[V::List(vec![sq(1.0, 0.0), sq(2.0, 1.0), sq(1.0, 2.0)])],
        )
        .unwrap();
        let b = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.5, 0.5, 0.5]), pt(&[3.0, 3.0, 1.5])],
        )
        .unwrap();
        let e = cut(&odd, &b).unwrap_err().to_string();
        assert!(e.contains("difference") && e.contains("exact"), "{e}");
    }

    /// A 0.2 m square profile, a path and the cut arguments `[start_cut, end_cut, start_n, end_n]`.
    fn cut_sweep(path: &[[f64; 3]], cuts: [Value; 4]) -> Result<Value, Error> {
        let sq = apply(
            Op::Rectangle,
            Plane::Profile,
            &[pt(&[-0.1, -0.1]), pt(&[0.1, 0.1])],
        )
        .unwrap();
        let path = V::List(path.iter().map(|p| pt(p)).collect());
        let [sc, ec, sn, en] = cuts;
        apply(
            Op::Sweep,
            Plane::Xy,
            &[sq, path, Value::Number(0.0), sc, ec, sn, en],
        )
    }

    fn text(s: &str) -> Value {
        Value::String(s.into())
    }

    fn none() -> [Value; 4] {
        [Value::Null, Value::Null, Value::Null, Value::Null]
    }

    #[test]
    fn a_plane_cut_end_slides_the_faces_onto_the_plane() {
        let mut cuts = none();
        cuts[1] = text("plane");
        cuts[3] = pt(&[1.0, 0.0, 1.0]);
        let s = cut_sweep(&[[0.0; 3], [4.0, 0.0, 0.0]], cuts).unwrap();
        assert!((volume(&s) - 0.16).abs() < 1e-12);
        let g = &flatten(&s).unwrap()[0];
        let Some(Exact::Body { body }) = &g.exact else {
            panic!("a cut end has an exact solid");
        };
        assert!((body.volume() - 0.16).abs() < 1e-9, "{}", body.volume());
        let pts = &g.solid().unwrap().points;
        let at_end = |z: f64| {
            pts.iter()
                .filter(move |p| (p[2] - z).abs() < 1e-12 && p[0] > 2.0)
        };
        assert!(at_end(0.1).all(|p| (p[0] - 3.9).abs() < 1e-12));
        assert!(at_end(-0.1).all(|p| (p[0] - 4.1).abs() < 1e-12));
    }

    /// The end planes, length and volume of a sloped member with plumb ends, forwards and
    /// reversed, and of a level mitred corner: nothing is longer at one end than the other.
    #[test]
    fn a_sloped_member_with_plumb_ends_is_cut_the_same_at_both_ends() {
        let v = text("vertical");
        for path in [
            [[0.0, 0.0, 0.0], [4.0, 0.0, 2.0]],
            [[4.0, 0.0, 2.0], [0.0, 0.0, 0.0]],
        ] {
            let s = cut_sweep(&path, [v.clone(), v.clone(), Value::Null, Value::Null]).unwrap();
            let g = flatten(&s).unwrap();
            let Some(Exact::Body { body }) = &g[0].exact else {
                panic!("a cut end has an exact solid");
            };
            let mesh = g[0].solid().unwrap();
            // Section 0.2 x 0.2 square to the path, 4.472 m long: the plumb cuts only slide.
            let want = 0.04 * (16.0f64 + 4.0).sqrt();
            assert!((body.volume() - want).abs() < 1e-9, "{}", body.volume());
            assert!((mesh.volume() - want).abs() < 1e-9, "{}", mesh.volume());
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for p in &mesh.points {
                lo = lo.min(p[0]);
                hi = hi.max(p[0]);
            }
            // The ends lean alike at both ends of the member:
            let (below, above) = (lo.abs(), (hi - 4.0).abs());
            assert!((below - above).abs() < 1e-9, "start {lo}, end {hi}");
        }
        // A level corner of two pieces: they meet in a mitre, 0.2 m wide, 2 m each.
        let sq = apply(
            Op::Rectangle,
            Plane::Profile,
            &[pt(&[-0.1, -0.1]), pt(&[0.1, 0.1])],
        )
        .unwrap();
        let path = V::List(
            [[0.0; 3], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0]]
                .iter()
                .map(|p| pt(p))
                .collect(),
        );
        let s = apply(Op::Sweep, Plane::Xy, &[sq, path]).unwrap();
        let g = flatten(&s).unwrap();
        assert_eq!(g.len(), 2);
        let ext = |k: usize, axis: usize| {
            let pts = &g[k].solid().unwrap().points;
            (
                pts.iter().map(|p| p[axis]).fold(f64::MAX, f64::min),
                pts.iter().map(|p| p[axis]).fold(f64::MIN, f64::max),
            )
        };
        let (x0, x1) = ext(0, 0);
        assert!(
            (x0 - 0.0).abs() < 1e-9 && (x1 - 2.1).abs() < 1e-9,
            "{x0} {x1}"
        );
        let (y0, y1) = ext(1, 1);
        assert!(
            (y0 - (-0.1)).abs() < 1e-9 && (y1 - 2.0).abs() < 1e-9,
            "{y0} {y1}"
        );
    }

    #[test]
    fn a_hand_lofted_mitred_round_stretch_is_exact() {
        // A stretch of a round rail along x, 2 m long on its axis, mitred at its end by a
        // plane at 45 degrees to it (normal (1, 1, 0)): the way a railing lofts each stretch.
        let r = 0.02;
        let ring = |mitre: bool| -> V {
            let pts = (0..32).map(|k| {
                let t = f64::from(k) * std::f64::consts::TAU / 32.0;
                let (y, z) = (r * t.cos(), r * t.sin());
                let x = if mitre { 2.0 - y } else { 0.0 };
                pt(&[x, y, z])
            });
            V::List(pts.collect())
        };
        let s = apply(
            Op::Loft,
            Plane::Xy,
            &[V::List(vec![ring(false), ring(true)])],
        )
        .unwrap();
        let g = &flatten(&s).unwrap()[0];
        let Some(Exact::Body { body }) = &g.exact else {
            panic!("a mitred loft of flat sections has an exact body");
        };
        assert!(matches!(body, Body::Difference { .. }));
        let (e, m) = (body.volume(), g.solid().unwrap().volume());
        // The axis is 2 m long: the mitre only trades a wedge from one side to the other.
        assert!((e - m).abs() < 1e-6 * m, "{e} {m}");
        let want = 0.5 * 32.0 * r * r * (std::f64::consts::TAU / 32.0).sin() * 2.0;
        assert!((e - want).abs() < 1e-6 * want, "{e} {want}");
    }

    #[test]
    fn a_round_section_mitred_at_a_bend_is_exact() {
        let disc = apply(
            Op::Circle,
            Plane::Profile,
            &[pt(&[0.0, 0.0]), Value::Number(0.05), Value::Null],
        )
        .unwrap();
        let path = V::List(
            [[0.0; 3], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0]]
                .iter()
                .map(|p| pt(p))
                .collect(),
        );
        let s = apply(Op::Sweep, Plane::Xy, &[disc, path]).unwrap();
        let g = flatten(&s).unwrap();
        assert_eq!(g.len(), 2);
        let mut total = 0.0;
        for p in &g {
            let Some(Exact::Body { body }) = &p.exact else {
                panic!("a mitred round piece has an exact body");
            };
            assert!(matches!(body, Body::Difference { .. }));
            // The exact volume agrees with the mesh (a polygon of the circle) within the
            // chord error.
            let (e, m) = (body.volume(), p.solid().unwrap().volume());
            assert!((e - m).abs() < 5e-3 * e, "{e} {m}");
            total += e;
        }
        // The mitre loses and gains the same wedge: pi r^2 times the centre-line length.
        let want = std::f64::consts::PI * 0.05 * 0.05 * 4.0;
        assert!((total - want).abs() < 1e-4 * want, "{total} {want}");
    }

    #[test]
    fn vertical_and_horizontal_ends_lie_on_their_planes() {
        let path = [[0.0; 3], [3.4641016151377544, 0.0, 2.0]];
        let mut cuts = none();
        cuts[1] = text("vertical");
        let g = &flatten(&cut_sweep(&path, cuts).unwrap()).unwrap()[0];
        let pts = &g.solid().unwrap().points;
        assert!(
            pts[4..]
                .iter()
                .all(|p| (p[0] - 3.4641016151377544).abs() < 1e-9)
        );
        let mut cuts = none();
        cuts[1] = text("horizontal");
        let g = &flatten(&cut_sweep(&path, cuts).unwrap()).unwrap()[0];
        let pts = &g.solid().unwrap().points;
        assert!(pts[4..].iter().all(|p| (p[2] - 2.0).abs() < 1e-9));
        // A start cut by `horizontal` is the plane z = 0.
        let mut cuts = none();
        cuts[0] = text("horizontal");
        let g = &flatten(&cut_sweep(&path, cuts).unwrap()).unwrap()[0];
        assert!(
            g.solid().unwrap().points[..4]
                .iter()
                .all(|p| p[2].abs() < 1e-9)
        );
    }

    #[test]
    fn a_bend_is_mitred_without_overlap_or_gap() {
        let s = cut_sweep(&[[0.0; 3], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0]], none()).unwrap();
        assert!((volume(&s) - 0.16).abs() < 1e-12, "{}", volume(&s));
        let g = flatten(&s).unwrap();
        let (a, b) = (g[0].solid().unwrap(), g[1].solid().unwrap());
        // The end of the first piece is the start of the second, point for point, on the
        // plane through the bend whose normal bisects the two directions.
        let n = unit([1.0, 1.0, 0.0]);
        let mut first: Vec<V3> = a.points[4..].to_vec();
        let mut second: Vec<V3> = b.points[..4].to_vec();
        for p in first.iter().chain(&second) {
            assert!(dot(n, sub(*p, [2.0, 0.0, 0.0])).abs() < 1e-12);
        }
        let key = |p: &V3| {
            (p[0] * 1e6).round() as i64 * 1_000_000_000
                + (p[1] * 1e6).round() as i64 * 1000
                + (p[2] * 1e6).round() as i64
        };
        first.sort_by_key(key);
        second.sort_by_key(key);
        for (p, q) in first.iter().zip(&second) {
            assert!(norm(sub(*p, *q)) < 1e-12, "{p:?} {q:?}");
        }
    }

    #[test]
    fn steep_cuts_and_sharp_bends_are_refused() {
        let mut cuts = none();
        cuts[1] = text("plane");
        // 85 degrees from the path.
        cuts[3] = pt(&[0.0871557427476582, 0.0, 0.9961946980917455]);
        let e = cut_sweep(&[[0.0; 3], [4.0, 0.0, 0.0]], cuts).unwrap_err();
        assert!(e.to_string().contains("80 degrees"), "{e}");
        // Exactly 79 degrees is allowed.
        let mut cuts = none();
        cuts[1] = text("plane");
        cuts[3] = pt(&[0.19080899537654492, 0.0, 0.981627183447664]);
        assert!(cut_sweep(&[[0.0; 3], [4.0, 0.0, 0.0]], cuts).is_ok());
        let e = cut_sweep(&[[0.0; 3], [2.0, 0.0, 0.0], [0.134, 0.5, 0.0]], none()).unwrap_err();
        assert!(e.to_string().contains("150 degrees"), "{e}");
        let mut cuts = none();
        cuts[1] = text("horizontal");
        assert!(cut_sweep(&[[0.0; 3], [4.0, 0.0, 0.0]], cuts).is_err());
        let mut cuts = none();
        cuts[1] = text("plane");
        assert!(
            cut_sweep(&[[0.0; 3], [4.0, 0.0, 0.0]], cuts).is_err(),
            "normal missing"
        );
        // Two cuts that cross inside a short piece leave no length.
        let cuts = [
            text("plane"),
            text("plane"),
            pt(&[-1.0, 0.0, -1.0]),
            pt(&[1.0, 0.0, -1.0]),
        ];
        let e = cut_sweep(&[[0.0; 3], [0.05, 0.0, 0.0]], cuts).unwrap_err();
        assert!(e.to_string().contains("no length"), "{e}");
    }

    #[test]
    fn sweep_and_cylinder() {
        let sq = apply(
            Op::Rectangle,
            Plane::Profile,
            &[pt(&[-0.05, -0.05]), pt(&[0.05, 0.05])],
        )
        .unwrap();
        let path = V::List(vec![pt(&[0.0, 0.0, 0.0]), pt(&[3.0, 0.0, 4.0])]);
        let s = apply(Op::Sweep, Plane::Xy, &[sq, path]).unwrap();
        assert!((volume(&s) - 0.01 * 5.0).abs() < 1e-12);
        // The exact solid is the same square, pulled along the path.
        let g = &flatten(&s).unwrap()[0];
        let Some(Exact::Body {
            body:
                Body::Extrusion {
                    outer,
                    holes,
                    direction,
                },
        }) = &g.exact
        else {
            panic!("a sweep of one area is one extrusion")
        };
        assert_eq!((outer.0.len(), holes.len()), (4, 0));
        assert_eq!(*direction, [3.0, 0.0, 4.0]);
        // The outer loop turns counter-clockwise seen against the direction, as in extrude.
        let corners: Vec<V3> = outer.0.iter().map(|c| c.ends().0).collect();
        let turn = (0..corners.len()).fold([0.0; 3], |acc, i| {
            add(acc, cross(corners[i], corners[(i + 1) % corners.len()]))
        });
        assert!(dot(turn, *direction) > 0.0, "{turn:?}");
        for c in &outer.0 {
            let (p, _) = c.ends();
            assert!((p[0] * 3.0 + p[2] * 4.0).abs() < 1e-12);
            assert!(
                g.solid()
                    .unwrap()
                    .points
                    .iter()
                    .any(|q| norm(sub(p, *q)) < 1e-12)
            );
        }
        let c = apply(
            Op::Cylinder,
            Plane::Xy,
            &[pt(&[0.0, 0.0, 0.0]), pt(&[0.0, 0.0, 2.0]), n(0.5)],
        )
        .unwrap();
        // 24-gon prism.
        let expected = 0.5 * 24.0 * 0.25 * (std::f64::consts::TAU / 24.0).sin() * 2.0;
        assert!((volume(&c) - expected).abs() < 1e-12);
    }

    #[test]
    fn revolve_a_rectangle_into_a_ring() {
        let r = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[1.0, 0.0]), pt(&[2.0, 1.0])],
        )
        .unwrap();
        let s = apply(
            Op::Revolve,
            Plane::Xy,
            &[
                r,
                pt(&[0.0, 0.0, 0.0]),
                pt(&[0.0, 0.0, 1.0]),
                n(360.0),
                n(96.0),
            ],
        )
        .unwrap();
        let exact = std::f64::consts::PI * (4.0 - 1.0);
        assert!((volume(&s) - exact).abs() / exact < 0.01);
    }

    fn revolve_args(r: V, angle: f64, rise: Option<f64>) -> Vec<V> {
        let mut a = vec![
            r,
            pt(&[0.0, 0.0, 0.0]),
            pt(&[0.0, 0.0, 1.0]),
            n(angle),
            n(720.0),
        ];
        if let Some(rise) = rise {
            a.push(n(rise));
        }
        a
    }

    #[test]
    fn revolve_is_exact_with_and_without_a_rise() {
        // Rectangle 0.2 x 0.4 m, its centre 4 m from the axis, a quarter turn.
        let r = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[3.9, -0.2]), pt(&[4.1, 0.2])],
        )
        .unwrap();
        let s = apply(Op::Revolve, Plane::Xy, &revolve_args(r, 90.0, None)).unwrap();
        let want = 0.08 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!(
            (exact_volume(&s) - want).abs() < 1e-9,
            "{}",
            exact_volume(&s)
        );
        // The waist slab of a curved stair: 1.0 x 0.15 m, centre 3 m out, rising 3 m.
        let r = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[2.5, 0.0]), pt(&[3.5, 0.15])],
        )
        .unwrap();
        let s = apply(Op::Revolve, Plane::Xy, &revolve_args(r, 90.0, Some(3.0))).unwrap();
        let want = 0.15 * 1.0 * 3.0 * std::f64::consts::FRAC_PI_2;
        assert!((exact_volume(&s) - want).abs() < 1e-9);
        // The mesh climbs too (a fine one, here): the last ring is 3 m above the first.
        let top = flatten(&s).unwrap()[0].solid().unwrap().clone();
        let zmax = top.points.iter().map(|p| p[2]).fold(f64::MIN, f64::max);
        assert!((zmax - 3.15).abs() < 1e-9, "{zmax}");
        assert!(
            (top.volume() - want).abs() / want < 1e-2,
            "{} vs {want}",
            top.volume()
        );
    }

    #[test]
    fn a_helical_handrail_has_the_volume_of_its_path() {
        let c = apply(Op::Circle, Plane::Xz, &[pt(&[0.75, 1.0]), n(0.02), n(48.0)]).unwrap();
        let s = apply(Op::Revolve, Plane::Xy, &revolve_args(c, 336.0, Some(2.8))).unwrap();
        let want = std::f64::consts::PI * 0.02_f64.powi(2) * 0.75 * 336.0_f64.to_radians();
        assert!(
            (exact_volume(&s) - want).abs() < 1e-9,
            "{}",
            exact_volume(&s)
        );
        assert!((want - 0.005527).abs() < 1e-6);
    }

    #[test]
    fn a_climbing_revolve_that_overlaps_itself_is_refused() {
        let r = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[1.0, 0.0]), pt(&[2.0, 0.5])],
        )
        .unwrap();
        // One turn, rising 0.4 m: the profile is 0.5 m tall.
        let e = apply(
            Op::Revolve,
            Plane::Xy,
            &revolve_args(r.clone(), 360.0, Some(0.4)),
        )
        .unwrap_err();
        assert!(e.to_string().contains("overlaps itself"), "{e}");
        // Rising more than its height is fine, and so is a part turn.
        assert!(
            apply(
                Op::Revolve,
                Plane::Xy,
                &revolve_args(r.clone(), 360.0, Some(0.6))
            )
            .is_ok()
        );
        assert!(apply(Op::Revolve, Plane::Xy, &revolve_args(r, 200.0, Some(0.1))).is_ok());
    }

    #[test]
    fn a_profile_off_the_axis_plane_has_no_exact_revolution() {
        // A square in the xy plane revolved about z: it lies square to the axis.
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[1.0, 0.0]), pt(&[2.0, 1.0])],
        )
        .unwrap();
        let s = apply(Op::Revolve, Plane::Xy, &revolve_args(r, 90.0, None)).unwrap();
        assert!(flatten(&s).unwrap()[0].exact.is_none());
    }

    fn sash() -> V {
        apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.0, 0.0, 0.0]), pt(&[1.0, 0.1, 2.0])],
        )
        .unwrap()
    }

    fn corners(v: &V) -> ([f64; 3], [f64; 3]) {
        mesh_bounds(flatten(v).unwrap()[0].solid().unwrap())
    }

    #[test]
    fn rotate_about_a_level_axis_opens_a_top_hung_sash() {
        // Proposal 0020, test 3: +90 degrees about the hinge line through [0, 0, 2] along x.
        let args = |angle: f64, axis: &[f64]| {
            vec![sash(), pt(&[0.0, 0.0, 2.0]), V::Number(angle), pt(axis)]
        };
        let open = apply(Op::Rotate, Plane::Xy, &args(90.0, &[1.0, 0.0, 0.0])).unwrap();
        let (lo, hi) = corners(&open);
        for (got, want) in lo
            .iter()
            .zip([0.0, 0.0, 2.0])
            .chain(hi.iter().zip([1.0, 2.0, 2.1]))
        {
            assert!((got - want).abs() < 1e-9, "{lo:?} {hi:?}");
        }
        assert!((volume(&open) - 0.2).abs() < 1e-12);
        // The other way (-90 degrees) and the opposite axis lie on the other side.
        let back = apply(Op::Rotate, Plane::Xy, &args(-90.0, &[1.0, 0.0, 0.0])).unwrap();
        let (lo, hi) = corners(&back);
        assert!((lo[1] + 2.0).abs() < 1e-9 && hi[1].abs() < 1e-9 && (lo[2] - 1.9).abs() < 1e-9);
        let opposite = apply(Op::Rotate, Plane::Xy, &args(90.0, &[-1.0, 0.0, 0.0])).unwrap();
        assert_eq!(corners(&opposite).0[1].round(), -2.0);
        // The length of the axis does not count.
        let long = apply(Op::Rotate, Plane::Xy, &args(90.0, &[5.0, 0.0, 0.0])).unwrap();
        assert!((corners(&long).1[1] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn rotate_with_the_z_axis_is_the_rotate_without_one() {
        let plain = apply(
            Op::Rotate,
            Plane::Xy,
            &[sash(), pt(&[0.0, 0.0, 0.0]), V::Number(90.0)],
        )
        .unwrap();
        for axis in [[0.0, 0.0, 1.0], [0.0, 0.0, 5.0]] {
            let with = apply(
                Op::Rotate,
                Plane::Xy,
                &[sash(), pt(&[0.0, 0.0, 0.0]), V::Number(90.0), pt(&axis)],
            )
            .unwrap();
            let (a, b) = (corners(&plain), corners(&with));
            for k in 0..3 {
                assert!((a.0[k] - b.0[k]).abs() < 1e-9 && (a.1[k] - b.1[k]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn rotate_refuses_an_axis_without_a_direction_a_2d_centre_or_2d_geometry() {
        let turn = |g: V, c: &[f64], axis: &[f64]| {
            apply(
                Op::Rotate,
                Plane::Xy,
                &[g, pt(c), V::Number(90.0), pt(axis)],
            )
        };
        let e = turn(sash(), &[0.0, 0.0, 0.0], &[0.0, 0.0, 0.0]).unwrap_err();
        assert!(e.to_string().contains("axis"), "{e}");
        let e = turn(sash(), &[0.0, 0.0], &[1.0, 0.0, 0.0]).unwrap_err();
        assert!(e.to_string().contains("3D"), "{e}");
        let rect = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), pt(&[1.0, 1.0])],
        )
        .unwrap();
        let e = turn(rect, &[0.0, 0.0, 0.0], &[1.0, 0.0, 0.0]).unwrap_err();
        assert!(e.to_string().contains("3D geometry"), "{e}");
    }

    #[test]
    fn mirror_keeps_volume_positive() {
        let b = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.0, 0.0, 0.0]), pt(&[1.0, 1.0, 1.0])],
        )
        .unwrap();
        let m = apply(Op::Mirror, Plane::Xy, &[b, V::String("x".into())]).unwrap();
        let g = &flatten(&m).unwrap()[0];
        assert!(g.solid().unwrap().points.iter().all(|p| p[0] <= 0.0));
        assert!((volume(&m) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn move_and_rotate() {
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), pt(&[1.0, 1.0])],
        )
        .unwrap();
        let m = apply(Op::Move, Plane::Xy, &[r.clone(), pt(&[2.0, 0.0])]).unwrap();
        let rot = apply(Op::Rotate, Plane::Xy, &[m, pt(&[0.0, 0.0]), n(90.0)]).unwrap();
        let Shape::Region { shape, .. } = &flatten(&rot).unwrap()[0].shape else {
            panic!()
        };
        let c = shape.0[0].exterior().0[0];
        assert!((c.x - 0.0).abs() < 1e-12 && (c.y - 2.0).abs() < 1e-12);
    }

    #[test]
    fn arc_point_count() {
        let a = apply(
            Op::Arc,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), n(1.0), n(0.0), n(90.0)],
        )
        .unwrap();
        let Shape::Curve { points, .. } = &flatten(&a).unwrap()[0].shape else {
            panic!()
        };
        assert_eq!(points.len(), 10); // floor(32 × 90 / 360) + 2
    }

    #[test]
    fn a_circle_cut_by_a_straight_edge_has_exact_boundary_curves() {
        // opo-rs#266: the half of a unit circle left by a rectangle over its upper half.
        let c = apply(
            Op::Circle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), Value::Number(1.0)],
        )
        .unwrap();
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[-2.0, 0.0]), pt(&[2.0, 2.0])],
        )
        .unwrap();
        let d = apply(Op::Difference, Plane::Xy, &[c, r]).unwrap();
        let rings = apply(Op::BoundaryCurves, Plane::Xy, &[d]).unwrap();
        let rings = flatten(&rings).unwrap();
        assert_eq!(rings.len(), 1);
        let Some(Exact::Curves { curves, .. }) = &rings[0].exact else {
            panic!("the boundary has no exact curves");
        };
        // A line along the cut and the arcs of the lower half circle.
        assert_eq!(curves.iter().filter(|c| c.degree == 1).count(), 1);
        assert!(curves.iter().any(|c| c.degree == 2));
    }

    #[test]
    fn boundary_curves_are_closed_rings() {
        let r = apply(
            Op::Rectangle,
            Plane::Xy,
            &[pt(&[0.0, 0.0]), pt(&[1.0, 1.0])],
        )
        .unwrap();
        let c = apply(Op::BoundaryCurves, Plane::Xy, &[r]).unwrap();
        let Shape::Curve { points, .. } = &flatten(&c).unwrap()[0].shape else {
            panic!()
        };
        assert_eq!(points.first(), points.last());
    }

    #[test]
    fn bad_arguments_are_errors() {
        assert!(apply(Op::Rectangle, Plane::Xy, &[n(1.0), pt(&[1.0, 1.0])]).is_err());
        assert!(apply(Op::Mirror, Plane::Xy, &[V::Null, V::String("z".into())]).is_err());
        assert!(apply(Op::Difference, Plane::Xy, &[V::Null, V::Null]).is_err());
    }

    fn faces(v: &V) -> Vec<Geometry> {
        flatten(v).unwrap()
    }
    fn body(g: &Geometry) -> &Body {
        match &g.exact {
            Some(Exact::Body { body }) => body,
            other => panic!("no exact face: {other:?}"),
        }
    }
    fn rect(plane: Plane, w: f64, h: f64) -> V {
        apply(Op::Rectangle, plane, &[pt(&[0.0, 0.0]), pt(&[w, h])]).unwrap()
    }

    #[test]
    fn a_face_has_the_normal_of_its_plane() {
        for (plane, normal) in [
            (Plane::Xy, [0.0, 0.0, 1.0]),
            (Plane::Xz, [0.0, 1.0, 0.0]),
            (Plane::Yz, [1.0, 0.0, 0.0]),
        ] {
            let f = apply(Op::Face, plane, &[rect(plane, 1.5, 2.4)]).unwrap();
            let g = faces(&f);
            assert_eq!(g.len(), 1);
            let b = body(&g[0]);
            assert!(b.is_face() && b.volume() == 0.0);
            assert!((b.face_area().unwrap() - 3.6).abs() < 1e-12);
            let got = b.face_normal().unwrap();
            assert!(got.iter().zip(normal).all(|(a, e)| (a - e).abs() < 1e-12));
            // The mesh turns the same way: its triangles' normals agree with the face's.
            let Shape::Face(m) = &g[0].shape else {
                panic!("not a face")
            };
            assert_eq!(m.faces.len(), 2);
            for &[a, b, c] in &m.faces {
                let t = cross(sub(m.points[b], m.points[a]), sub(m.points[c], m.points[a]));
                assert!(dot(t, normal) > 0.0);
            }
            assert!(g[0].solid().is_none());
        }
    }

    #[test]
    fn a_face_with_holes_and_arcs_is_measured_exactly() {
        let big = rect(Plane::Xz, 1.5, 2.4);
        let hole = apply(Op::Circle, Plane::Xz, &[pt(&[0.75, 1.2]), n(0.2), n(24.0)]).unwrap();
        let f = apply(Op::Face, Plane::Xz, &[big, V::List(vec![hole])]).unwrap();
        let g = faces(&f);
        let want = 3.6 - std::f64::consts::PI * 0.04;
        assert!((body(&g[0]).face_area().unwrap() - want).abs() < 1e-12);
    }

    #[test]
    fn a_face_moves_turns_and_mirrors_with_its_normal() {
        let f = apply(Op::Face, Plane::Xz, &[rect(Plane::Xz, 1.0, 2.0)]).unwrap();
        let moved = apply(Op::Move, Plane::Xy, &[f.clone(), pt(&[1.0, 2.0, 3.0])]).unwrap();
        assert_eq!(
            body(&faces(&moved)[0]).face_normal().unwrap(),
            [0.0, 1.0, 0.0]
        );
        let turned = apply(
            Op::Rotate,
            Plane::Xy,
            &[f.clone(), pt(&[0.0, 0.0, 0.0]), n(90.0)],
        )
        .unwrap();
        let t = body(&faces(&turned)[0]).face_normal().unwrap();
        assert!((t[0] + 1.0).abs() < 1e-12 && t[1].abs() < 1e-12);
        let mirrored = apply(Op::Mirror, Plane::Xy, &[f, V::String("y".into())]).unwrap();
        let g = faces(&mirrored);
        let m = body(&g[0]).face_normal().unwrap();
        assert!((m[1] + 1.0).abs() < 1e-12);
        let Shape::Face(mesh) = &g[0].shape else {
            panic!("not a face")
        };
        let [a, b, c] = mesh.faces[0];
        let tri = cross(
            sub(mesh.points[b], mesh.points[a]),
            sub(mesh.points[c], mesh.points[a]),
        );
        assert!(tri[1] < 0.0);
    }

    #[test]
    fn a_face_is_not_a_region_or_a_solid() {
        let f = apply(Op::Face, Plane::Xz, &[rect(Plane::Xz, 1.0, 1.0)]).unwrap();
        let e = apply(Op::Extrude, Plane::Xz, &[f.clone(), n(0.0), n(1.0)]).unwrap_err();
        assert!(e.to_string().contains("face"), "{e}");
        assert!(
            apply(
                Op::Difference,
                Plane::Xz,
                &[f.clone(), rect(Plane::Xz, 1.0, 1.0)]
            )
            .is_err()
        );
        let solid = apply(Op::Box, Plane::Xy, &[pt(&[0.0; 3]), pt(&[1.0; 3])]).unwrap();
        assert!(apply(Op::Difference, Plane::Xy, &[solid, f]).is_err());
    }

    #[test]
    fn a_region_with_no_area_or_in_the_profile_plane_has_no_face() {
        let flat = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[0.0, 0.0]), pt(&[0.0, 1.0])],
        )
        .unwrap();
        let e = apply(Op::Face, Plane::Xz, &[flat]).unwrap_err();
        assert!(e.to_string().contains("no area"), "{e}");
        let p = rect(Plane::Profile, 1.0, 1.0);
        assert!(apply(Op::Face, Plane::Profile, &[p]).is_err());
    }

    #[test]
    fn a_region_of_two_parts_is_two_faces() {
        let a = rect(Plane::Xz, 1.0, 1.0);
        let b = apply(
            Op::Rectangle,
            Plane::Xz,
            &[pt(&[2.0, 0.0]), pt(&[3.0, 2.0])],
        )
        .unwrap();
        let u = apply(Op::Union, Plane::Xz, &[V::List(vec![a, b])]).unwrap();
        let f = apply(Op::Face, Plane::Xz, &[u]).unwrap();
        let g = faces(&f);
        assert_eq!(g.len(), 2);
        let total: f64 = g.iter().map(|g| body(g).face_area().unwrap()).sum();
        assert!((total - 3.0).abs() < 1e-12);
    }

    fn faces_value(faces: &[Vec<[f64; 3]>]) -> V {
        V::List(
            faces
                .iter()
                .map(|f| V::List(f.iter().map(|p| pt(p)).collect()))
                .collect(),
        )
    }

    fn unit_cube() -> Vec<Vec<[f64; 3]>> {
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        vec![
            vec![p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            vec![p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
            vec![p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
            vec![p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)],
            vec![p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)],
        ]
    }

    #[test]
    fn polyhedron_is_an_exact_body_with_a_closed_mesh() {
        let v = apply(Op::Polyhedron, Plane::Xy, &[faces_value(&unit_cube())]).unwrap();
        assert!(matches!(body_of(&v), Body::Polyhedron { .. }));
        assert!(
            (volume(&v) - 1.0).abs() < 1e-12,
            "mesh volume {}",
            volume(&v)
        );
        assert!((body_of(&v).volume() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn polyhedron_mesh_of_a_concave_face_has_the_right_volume() {
        // An L-shaped prism: area 3 (2 x 2 less 1 x 1), 1 m high: volume 3.
        let l = [[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]];
        let at = |p: [f64; 2], z: f64| [p[0], p[1], z];
        let mut faces = vec![
            l.iter().rev().map(|&p| at(p, 0.0)).collect::<Vec<_>>(),
            l.iter().map(|&p| at(p, 1.0)).collect::<Vec<_>>(),
        ];
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            faces.push(vec![at(a, 0.), at(b, 0.), at(b, 1.), at(a, 1.)]);
        }
        let v = apply(Op::Polyhedron, Plane::Xy, &[faces_value(&faces)]).unwrap();
        assert!((volume(&v) - 3.0).abs() < 1e-12, "{}", volume(&v));
        assert!((body_of(&v).volume() - 3.0).abs() < 1e-12);
    }

    #[test]
    fn polyhedron_refusals_name_the_step() {
        let mut open = unit_cube();
        open.remove(1);
        let e = apply(Op::Polyhedron, Plane::Xy, &[faces_value(&open)]).unwrap_err();
        assert!(e.to_string().contains("polyhedron"), "{e}");
        assert!(apply(Op::Polyhedron, Plane::Xy, &[V::Number(1.0)]).is_err());
    }

    #[test]
    fn a_polyhedron_is_not_cut_by_a_difference_in_this_slice() {
        let cube = apply(Op::Polyhedron, Plane::Xy, &[faces_value(&unit_cube())]).unwrap();
        let hole = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.2, 0.2, 0.2]), pt(&[0.4, 0.4, 0.4])],
        )
        .unwrap();
        let e = apply(Op::Difference, Plane::Xy, &[cube.clone(), hole.clone()]).unwrap_err();
        assert!(
            e.to_string().contains("polyhedron") || e.to_string().contains("loft"),
            "{e}"
        );
        let e = apply(Op::Difference, Plane::Xy, &[hole, cube]).unwrap_err();
        assert!(e.to_string().contains("difference"), "{e}");
    }

    #[test]
    fn a_polyhedron_moves_and_turns_exactly() {
        let cube = apply(Op::Polyhedron, Plane::Xy, &[faces_value(&unit_cube())]).unwrap();
        let moved = apply(Op::Move, Plane::Xy, &[cube.clone(), pt(&[1.0, 2.0, 3.0])]).unwrap();
        let Body::Polyhedron { faces } = body_of(&moved) else {
            panic!()
        };
        assert_eq!(faces[0][0], [1.0, 2.0, 3.0]);
        let turned = apply(
            Op::Rotate,
            Plane::Xy,
            &[cube, pt(&[0.0, 0.0, 0.0]), V::Number(90.0)],
        )
        .unwrap();
        assert!((body_of(&turned).volume() - 1.0).abs() < 1e-9);
    }

    fn step_args(angle: f64, bottom: [f64; 2]) -> Vec<V> {
        vec![
            pt(&[0.0, 0.0]),
            V::Number(0.05),
            V::Number(0.8),
            V::Number(0.0),
            V::Number(angle),
            V::Number(0.34),
            pt(&bottom),
        ]
    }

    #[test]
    fn spiral_step_is_an_exact_body_with_a_closed_mesh() {
        let v = apply(Op::SpiralStep, Plane::Xy, &step_args(24.0, [0.02, 0.19])).unwrap();
        assert!(matches!(body_of(&v), Body::SpiralStep { .. }));
        let exact = body_of(&v).volume();
        assert!((exact - 0.031377).abs() < 1e-6, "{exact}");
        // The display mesh is in slices of 3 degrees, each underside two flat triangles on a
        // twisted quad: within 2 % of the exact volume.
        assert!((volume(&v) - exact).abs() < 0.02 * exact, "{}", volume(&v));
        let v = apply(Op::SpiralStep, Plane::Xy, &step_args(-24.0, [0.02, 0.19])).unwrap();
        assert!(volume(&v) > 0.0, "a clockwise step looks outwards too");
    }

    #[test]
    fn spiral_step_refusals_name_the_step() {
        let e = apply(Op::SpiralStep, Plane::Xy, &step_args(0.0, [0.02, 0.19])).unwrap_err();
        assert!(e.to_string().contains("spiral_step"), "{e}");
        let e = apply(Op::SpiralStep, Plane::Xy, &step_args(24.0, [0.02, 0.4])).unwrap_err();
        assert!(e.to_string().contains("spiral_step"), "{e}");
    }

    #[test]
    fn a_spiral_step_is_not_cut_by_a_difference_nor_tilted() {
        let step = apply(Op::SpiralStep, Plane::Xy, &step_args(24.0, [0.02, 0.19])).unwrap();
        let hole = apply(
            Op::Box,
            Plane::Xy,
            &[pt(&[0.2, 0.2, 0.0]), pt(&[0.4, 0.4, 0.4])],
        )
        .unwrap();
        assert!(apply(Op::Difference, Plane::Xy, &[step.clone(), hole]).is_err());
        let turned = apply(
            Op::Rotate,
            Plane::Xy,
            &[step.clone(), pt(&[0.0, 0.0]), V::Number(90.0)],
        )
        .unwrap();
        assert!((body_of(&turned).volume() - 0.031377).abs() < 1e-6);
        let tilt = apply(
            Op::Rotate,
            Plane::Xy,
            &[
                step.clone(),
                pt(&[0.0, 0.0, 0.0]),
                V::Number(90.0),
                pt(&[1.0, 0.0, 0.0]),
            ],
        );
        assert!(tilt.unwrap_err().to_string().contains("spiral step"));
        let moved = apply(Op::Move, Plane::Xy, &[step, pt(&[1.0, 2.0, 3.0])]).unwrap();
        let Body::SpiralStep { center, top, .. } = body_of(&moved) else {
            panic!()
        };
        assert_eq!(center, [1.0, 2.0]);
        assert!((top - 3.34).abs() < 1e-12);
    }
}
