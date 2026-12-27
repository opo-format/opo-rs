//! A plan sheet: the plan of a scene as the application has worked it out, drawn without any
//! object behind it. [`plan_sheet_svg`] draws what it is given: the cut layers of walls and
//! other elements with the hatch of their material, then lines by their class (decision 0006).
//! It is how a reflected ceiling plan is drawn (proposal 0049): the sheet is the floor plan's,
//! seen through, so every point is at the same x and the same y as on the floor plan.

use std::fmt::Write as _;

use opo_model::{LineClass, TypeDefinition};
use opo_recipe::MultiPolygon;

use super::{
    Bounds, dashed_polyline, material_look, n, pen, region_fill, region_svg, stroke, svg_document,
};

/// One layer of a wall or another element, cut by the plan, to be hatched with the cut hatch
/// of its material.
#[derive(Debug, Clone)]
pub struct SheetLayer<'a> {
    /// Its area in plan.
    pub shape: MultiPolygon<f64>,
    /// The object whose `materials` and `hatches` give the look of `material`.
    pub def: &'a TypeDefinition,
    /// The material key.
    pub material: Option<String>,
    /// The element it belongs to (its position in the sheet's list of elements). Layers of
    /// one material join across elements, but never with another layer of their own.
    pub element: usize,
    /// Its position among the layers of its element.
    pub layer: usize,
}

/// A group of lines of one class on a plan sheet.
#[derive(Debug, Clone)]
pub struct SheetLines {
    /// The `class` of the SVG group that holds them, if it is to have one (so a reader of the
    /// SVG can tell which object a line belongs to; several groups may share one).
    pub group: Option<String>,
    /// How the lines are drawn: cut, projected, hidden, overhead…
    pub class: LineClass,
    /// The role of the lines (`opening` for the dashed lines of a swing, `jamb` for the
    /// dashed lines at the sides of an opening), which changes their pen, if any.
    pub role: Option<String>,
    /// The lines in world coordinates, in metres. A closed outline repeats its first point.
    pub polylines: Vec<Vec<[f64; 2]>>,
}

/// A text on a plan sheet, such as the number of a step.
#[derive(Debug, Clone)]
pub struct SheetText {
    /// What is written.
    pub value: String,
    /// The centre of the text in world coordinates, in metres.
    pub at: [f64; 2],
    /// The height of the letters on paper, in millimetres of the printed sheet.
    pub height_mm: f64,
}

/// A plan sheet (see the module).
#[derive(Debug, Clone, Default)]
pub struct PlanSheet<'a> {
    /// Lines drawn first, under the cut layers: what a wall in front of them hides (the grid
    /// of a ceiling runs under the walls, not over their hatch).
    pub under: Vec<SheetLines>,
    /// The cut layers.
    pub layers: Vec<SheetLayer<'a>>,
    /// The lines, drawn over the layers in the order given.
    pub lines: Vec<SheetLines>,
    /// The extent of the sheet as `[min, max]` in metres, in addition to what is drawn: two
    /// sheets of one scene given the same extent have the same frame, so one lies over the
    /// other.
    pub extent: Option<[[f64; 2]; 2]>,
    /// The texts, drawn over the lines.
    pub texts: Vec<SheetText>,
}

/// Draw a plan sheet at a drawing scale (1:`scale`). Coordinates are the world's: x to the
/// right, y up (the SVG's y is `-y`), nothing mirrored.
pub fn plan_sheet_svg(sheet: &PlanSheet<'_>, scale: f64) -> String {
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    if let Some([lo, hi]) = sheet.extent {
        bounds.add(lo);
        bounds.add(hi);
    }
    let (cut, thin) = (
        pen(Some(LineClass::Cut), None),
        pen(Some(LineClass::Projected), None),
    );
    let mut clip = 7000usize;
    draw_lines(&sheet.under, scale, &mut body, &mut bounds);
    if !sheet.layers.is_empty() {
        // The outline of all of it from the layers, so no seam shows where two meet.
        let all = opo_recipe::cuts::union_welded(sheet.layers.iter().map(|l| &l.shape));
        let merged = opo_recipe::cuts::merge_by_layer(
            sheet
                .layers
                .iter()
                .map(|l| (l.material.clone(), l.element, l.layer, l.shape.clone())),
        );
        region_fill(&all, &mut body, "#ffffff");
        for (material, element, shape) in &merged {
            let Some(layer) = sheet.layers.iter().find(|l| l.element == *element) else {
                continue;
            };
            let (hatch, _) = material_look(layer.def, material.as_deref());
            region_svg(
                shape,
                hatch.as_ref(),
                &thin,
                scale,
                &mut defs,
                &mut body,
                &mut clip,
                &mut bounds,
            );
        }
        region_svg(
            &all,
            None,
            &cut,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    }
    draw_lines(&sheet.lines, scale, &mut body, &mut bounds);
    for t in &sheet.texts {
        bounds.add(t.at);
        let size = (t.height_mm / 1000.0 * scale).max(1e-4);
        let escaped = t
            .value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        writeln!(
            body,
            "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\">{escaped}</text>",
            n(t.at[0]),
            n(-t.at[1]),
            n(size)
        )
        .unwrap();
    }
    let mut out = String::new();
    if !defs.is_empty() {
        writeln!(out, "<defs>\n{defs}</defs>").unwrap();
    }
    out.push_str(&body);
    svg_document(bounds, &out, true)
}

/// Lines by their class, one SVG group for each that has a name.
fn draw_lines(lines: &[SheetLines], scale: f64, body: &mut String, bounds: &mut Bounds) {
    for group in lines {
        if group.polylines.iter().all(|l| l.len() < 2) {
            continue;
        }
        if let Some(name) = &group.group {
            writeln!(body, "<g class=\"{name}\">").unwrap();
        }
        let p = pen(Some(group.class), group.role.as_deref());
        for line in group.polylines.iter().filter(|l| l.len() >= 2) {
            line.iter().for_each(|q| bounds.add(*q));
            if p.dash.is_empty() {
                let pts: Vec<String> = line
                    .iter()
                    .map(|q| format!("{},{}", n(q[0]), n(-q[1])))
                    .collect();
                writeln!(
                    body,
                    "<polyline points=\"{}\" {}/>",
                    pts.join(" "),
                    stroke(&p, scale)
                )
                .unwrap();
            } else {
                dashed_polyline(line, &p, scale, body);
            }
        }
        if group.group.is_some() {
            body.push_str("</g>\n");
        }
    }
}
