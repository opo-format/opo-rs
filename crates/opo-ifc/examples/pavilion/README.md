# Example pavilion (second example building)

A harder test building than the house: a six-sided hall with 135° corners and a rounded-corner
hip roof, a gallery with a spiral stair, a lift, columns and a beam, a round rotunda with a
suspended ceiling, arched doors and windows, round windows and a covered link between the two.

    python3 generate.py                       # writes pavilion.json (THETA turns the plan; FAST=1 uses flat heads)
    cargo run --release -p opo-ifc --example house_ifc LIBRARY/build pavilion.json pavilion.ifc
    python3 -I pictures.py OPO_BINARY LIBRARY/build pavilion.json pavilion.ifc OUT_DIR

The IFC file is generated and is not committed (decision 0016). Outside tools only
(IfcOpenShell, shapely, numpy, Pillow, Playwright).

Known faults, reported to the threads that own them (not hidden by this example):
- Round windows and arched doors share space with their wall in IFC (`ci/overlaps_ifc.py`).
- A closed circular wall, and any wall without a slab or roof, draws nothing in `opo section`;
  circular slabs have no layers in sections.
- The covered link has no side walls: a straight wall T-joined onto the full round wall is still
  refused ("lies along") after opo-rs#314. Set SIDEWALLS=1 for generate.py to try it.
- A wall under a conical (rounded-corner) roof is cut to the cone with a cone wedge in its `solids` list (proposal 0047, stage 4) at all six corners. The four walls with arched or round openings (North, East, South, South-west) do not take a list yet: the engine reports it and they keep the flat cut, up to 18 cm into the roof at each corner. West and North-west walls follow the cone.
- Arched and round openings are slow to build (about 5 s for this building).

## Ceiling objects and ceiling plan

The rotunda's suspended ceiling holds a downlight, a square diffuser and a concealed sprinkler (`area_hosted` in `pavilion.json`, proposal 0048). Each is an element that fills an opening in the ceiling. The ceiling plan: `python3 ../ceiling_spec.py pavilion.json 0 LIBRARY_BUILD spec.json`, then `opo scene spec.json --view ceiling -o ceiling.svg`.
