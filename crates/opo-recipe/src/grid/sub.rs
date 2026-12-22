//! A grid inside one cell (proposal 0031 §1): the edit `{cell, grid: {u, v}}`.

use super::*;

/// The grid laid inside one cell: its parts and inner segments.
#[derive(Debug, Clone)]
pub(super) struct Sub {
    /// Index of the subdivided cell in `Grid::cells`.
    pub(super) cell: usize,
    /// Sub-cells, row by row.
    pub(super) cells: Vec<Cell>,
    /// Inner segments: horizontal ones first, then vertical ones.
    pub(super) segments: Vec<Segment>,
    /// Indices of the edits that were applied to a sub-cell or an inner segment; they become
    /// unused if the sub-grid goes (replaced, or a component edit on its cell).
    pub(super) edits: Vec<usize>,
}

impl Grid {
    /// Index of a sub-cell by its id, as `(sub, cell)`.
    pub(super) fn sub_cell_index(&self, id: &str) -> Option<(usize, usize)> {
        self.subs
            .iter()
            .enumerate()
            .find_map(|(s, sub)| sub.cells.iter().position(|c| c.id == id).map(|c| (s, c)))
    }

    /// Index of an inner segment of a sub-grid by its id, as `(sub, segment)`.
    pub(super) fn sub_segment_index(&self, id: &str) -> Option<(usize, usize)> {
        self.subs
            .iter()
            .enumerate()
            .find_map(|(s, sub)| sub.segments.iter().position(|g| g.id == id).map(|g| (s, g)))
    }

    /// Take the sub-grid of a cell away; the edits that were applied to its parts become unused.
    pub(super) fn drop_sub(&mut self, cell: usize, unused: &mut [bool]) {
        if let Some(k) = self.subs.iter().position(|s| s.cell == cell) {
            for e in self.subs.remove(k).edits {
                unused[e] = true;
            }
        }
        self.cells[cell].parts.clear();
    }

    /// Lay the grid of the edit `e` inside the cell `id`. `false` if the edit is invalid.
    pub(super) fn grid_edit(&mut self, id: &str, e: &Value, unused: &mut [bool]) -> bool {
        // A cell edit with both `grid` and `component` (or `values`, which a cell with no
        // component of its own cannot use) is invalid, so is a grid on a polygon surface.
        if self.poly.is_some() || field(e, "component").is_some() || field(e, "values").is_some() {
            return false;
        }
        let Some(i) = self.cell_index(id) else {
            return false; // no such cell, or a sub-cell (no nesting)
        };
        if self.cells[i].empty {
            return false;
        }
        let Some(g) = field(e, "grid") else {
            return false;
        };
        let (Some(u), Some(v)) = (field(g, "u"), field(g, "v")) else {
            return false;
        };
        let (r, s0, s1, t0, t1) = self.cell_box(&self.cells[i]);
        let (Ok((ul, uc)), Ok((vl, vc))) = (
            read_layout(&opo_feel::layout(s1 - s0, u)),
            read_layout(&opo_feel::layout(t1 - t0, v)),
        ) else {
            return false;
        };
        // `classes` of a sub-grid names the class of the inner segments and of the sub-cells.
        let class = |k: &str| field(g, "classes").and_then(|c| text(c, k));
        let bar = class("segment").unwrap_or_else(|| "bar".into());
        let parent = self.cells[i].clone();
        self.drop_sub(i, unused);
        let run = self.runs[r].clone();
        let (nc, nr) = (uc.len(), vc.len());
        let mut sub = Sub {
            cell: i,
            cells: Vec::new(),
            segments: Vec::new(),
            edits: Vec::new(),
        };
        let seg = |direction: &'static str, line: usize, bay: usize, id: String, a: V3, b: V3| {
            let d = unit(sub_v(b, a));
            Segment {
                id,
                direction,
                line,
                bay,
                line_cls: "division".into(),
                cls: bar.clone(),
                start: a,
                end: b,
                normal: run.normal,
                trim_start: 0.0,
                trim_end: 0.0,
                start_cut_normal: [-d[0], -d[1], -d[2]],
                end_cut_normal: d,
                uv: None,
                edge: None,
                cells: Vec::new(),
                removed: false,
                parent: Some(parent.id.clone()),
                component: Value::Null,
                values: Value::Null,
            }
        };
        for (j, line) in vl.iter().enumerate() {
            if j == 0 || j + 1 == vl.len() {
                continue;
            }
            for (c, (b0, b1, _)) in uc.iter().enumerate() {
                let mut sg = seg(
                    "u",
                    j,
                    c,
                    format!("{id}/h{j}.{c}"),
                    run.at(s0 + b0, t0 + line.0),
                    run.at(s0 + b1, t0 + line.0),
                );
                sg.cells = vec![format!("{id}/c{c}.{}", j - 1), format!("{id}/c{c}.{j}")];
                sub.segments.push(sg);
            }
        }
        for (i2, line) in ul.iter().enumerate() {
            if i2 == 0 || i2 + 1 == ul.len() {
                continue;
            }
            for (r2, (b0, b1, _)) in vc.iter().enumerate() {
                let mut sg = seg(
                    "v",
                    i2,
                    r2,
                    format!("{id}/v{i2}.{r2}"),
                    run.at(s0 + line.0, t0 + b0),
                    run.at(s0 + line.0, t0 + b1),
                );
                sg.cells = vec![format!("{id}/c{}.{r2}", i2 - 1), format!("{id}/c{i2}.{r2}")];
                sub.segments.push(sg);
            }
        }
        let cell_cls = class("cell");
        for (r2, (b0, b1, rc)) in vc.iter().enumerate() {
            for (c, (a0, a1, cc)) in uc.iter().enumerate() {
                let cid = format!("{id}/c{c}.{r2}");
                let side = |k: usize| -> Vec<String> {
                    match k {
                        0 if r2 == 0 => self.side_ids(&parent, 0, s0 + a0, s0 + a1, 1e-9),
                        0 => vec![format!("{id}/h{r2}.{c}")],
                        1 if c == nc - 1 => self.side_ids(&parent, 1, t0 + b0, t0 + b1, 1e-9),
                        1 => vec![format!("{id}/v{}.{r2}", c + 1)],
                        2 if r2 == nr - 1 => self.side_ids(&parent, 2, s0 + a0, s0 + a1, 1e-9),
                        2 => vec![format!("{id}/h{}.{c}", r2 + 1)],
                        _ if c == 0 => self.side_ids(&parent, 3, t0 + b0, t0 + b1, 1e-9),
                        _ => vec![format!("{id}/v{c}.{r2}")],
                    }
                };
                sub.cells.push(Cell {
                    id: cid,
                    column: c,
                    row: r2,
                    columns: 1,
                    rows: 1,
                    cls: cell_cls
                        .clone()
                        .unwrap_or_else(|| if rc != "main" { rc.clone() } else { cc.clone() }),
                    column_cls: cc.clone(),
                    row_cls: rc.clone(),
                    component: Value::Null,
                    empty: false,
                    parent: Some(parent.id.clone()),
                    parts: Vec::new(),
                    sub_box: Some((r, s0 + a0, s0 + a1, t0 + b0, t0 + b1)),
                    values: Value::Null,
                    merged_into: None,
                    panel: None,
                    open_area: 0.0,
                    pieces: None,
                    shape: None,
                    edge_segs: (0..4).map(side).collect(),
                });
            }
        }
        let cell = &mut self.cells[i];
        cell.parts = sub.cells.iter().map(|c| c.id.clone()).collect();
        cell.component = Value::Null;
        self.subs.push(sub);
        true
    }

    /// Ids of the segments along one side of a cell (0 bottom, 1 right, 2 top, 3 left) whose
    /// extent along the side overlaps `lo..hi` by more than `tol`.
    pub(super) fn side_ids(
        &self,
        c: &Cell,
        side: usize,
        lo: f64,
        hi: f64,
        tol: f64,
    ) -> Vec<String> {
        let sides = self.cell_sides(c);
        let range = |k: usize| match side {
            0 | 2 => (self.columns[k].s0, self.columns[k].s1),
            _ => (self.rows[k].t0, self.rows[k].t1),
        };
        let at =
            |id: &str| -> Option<usize> { id.split('.').next_back().and_then(|n| n.parse().ok()) };
        sides[side]
            .iter()
            .filter(|id| {
                at(id).is_some_and(|k| {
                    let (x0, x1) = range(k);
                    hi.min(x1) - lo.max(x0) > tol
                })
            })
            .cloned()
            .collect()
    }

    /// Trims of the inner segments and panel outlines of the sub-cells, from the face widths of
    /// the members they meet (proposal 0031 §1).
    pub(super) fn finish_subs(
        &mut self,
        continuous: &str,
        widths: &BTreeMap<String, f64>,
        by_id: &mut BTreeMap<String, f64>,
    ) {
        for sub in &self.subs {
            for sg in &sub.segments {
                by_id.insert(sg.id.clone(), widths.get(&sg.cls).copied().unwrap_or(0.0));
            }
        }
        let mut subs = std::mem::take(&mut self.subs);
        for sub in &mut subs {
            let parent = self.cells[sub.cell].clone();
            let (r, _, _, _, _) = self.cell_box(&parent);
            let run = self.runs[r].clone();
            let frame = |side: usize, at: f64| -> f64 {
                self.side_ids(&parent, side, at, at, -1e-9)
                    .iter()
                    .filter_map(|i| by_id.get(i))
                    .fold(0.0_f64, |m, w| m.max(*w))
                    / 2.0
            };
            let pid = parent.id.clone();
            let (nc, nr) = (
                sub.cells.iter().filter(|c| c.row == 0).count(),
                sub.cells.iter().filter(|c| c.column == 0).count(),
            );
            let width = |id: &str| by_id.get(id).copied();
            let trims: Vec<(f64, f64)> = sub
                .segments
                .iter()
                .map(|sg| {
                    let horizontal = sg.direction == "u";
                    let at_t = dot(sub_v(sg.start, run.origin), run.up);
                    let at_s = dot(sub_v(sg.start, run.origin), run.dir);
                    // Position of the segment across its direction, in the surface frame.
                    let mut out = [0.0; 2];
                    for (end, o) in out.iter_mut().enumerate() {
                        let p = sg.bay + end;
                        let last = if horizontal { nc } else { nr };
                        *o = if p == 0 || p == last {
                            // The frame member of the cell this member butts into.
                            let (side, at) = match (horizontal, p == 0) {
                                (true, true) => (3, at_t),
                                (true, false) => (1, at_t),
                                (false, true) => (0, at_s),
                                (false, false) => (2, at_s),
                            };
                            frame(side, at)
                        } else if sg.direction == continuous {
                            0.0
                        } else {
                            let ids = if horizontal {
                                [
                                    format!("{pid}/v{p}.{}", sg.line),
                                    format!("{pid}/v{p}.{}", sg.line.wrapping_sub(1)),
                                ]
                            } else {
                                [
                                    format!("{pid}/h{p}.{}", sg.line),
                                    format!("{pid}/h{p}.{}", sg.line.wrapping_sub(1)),
                                ]
                            };
                            ids.iter().find_map(|i| width(i)).unwrap_or(0.0) / 2.0
                        };
                    }
                    (out[0], out[1])
                })
                .collect();
            for (sg, (a, b)) in sub.segments.iter_mut().zip(trims) {
                sg.trim_start = a;
                sg.trim_end = b;
            }
            for c in &mut sub.cells {
                let ins: Vec<f64> = c
                    .edge_segs
                    .iter()
                    .map(|ids| {
                        ids.iter()
                            .filter_map(|i| by_id.get(i))
                            .fold(0.0_f64, |m, w| m.max(*w))
                            / 2.0
                    })
                    .collect();
                let Some((r, a0, a1, b0, b1)) = c.sub_box else {
                    continue;
                };
                let run = &self.runs[r];
                let (x0, x1, y0, y1) = (a0 + ins[3], a1 - ins[1], b0 + ins[0], b1 - ins[2]);
                c.panel = Some((
                    vec![
                        run.at(x0, y0),
                        run.at(x1, y0),
                        run.at(x1, y1),
                        run.at(x0, y1),
                    ],
                    ins,
                ));
            }
        }
        self.subs = subs;
    }
}

fn sub_v(a: V3, b: V3) -> V3 {
    sub(a, b)
}
