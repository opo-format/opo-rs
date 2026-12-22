#!/usr/bin/env python3
"""Generate a big repeating building for size tests: `python3 generate.py FLOORS COLS ROWS OUT.json`.

Each floor is a grid of COLS x ROWS cells of 5 m. Every grid line is a wall of cell length: the
outside ones are brick cavity walls, the inside ones stud partitions, all meeting in tees and
crossings. Every inside wall has a door, every outside wall a window (long ones two), each floor
has a slab and two straight stairs. The default 10 7 3 gives 520 walls, 320 doors, 300 windows
and 20 stairs. The file is read by `house_ifc`; it is large and is not committed.
"""
import json
import sys

floors, cols, rows, out = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
CELL, H = 5.0, 3.0
BRICK, STUD = "library/objects/wall-brick-cavity", "library/objects/wall-stud-partition"
DOOR, WIN = "library/objects/door-single-swing", "library/objects/window-casement"
walls, hosted, free = [], [], []
for f in range(floors):
    start = len(walls)
    segs = []
    for j in range(rows + 1):
        for i in range(cols):
            segs.append(((i * CELL, j * CELL), ((i + 1) * CELL, j * CELL), j in (0, rows)))
    for i in range(cols + 1):
        for j in range(rows):
            segs.append(((i * CELL, j * CELL), (i * CELL, (j + 1) * CELL), i in (0, cols)))
    outer_windows = 0
    for k, (a, b, outer) in enumerate(segs):
        idx = len(walls)
        if outer:
            vals = {"is_external": True, "top_mode": "unconnected", "unconnected_height": H - 0.29}
            walls.append({"folder": BRICK, "storey": f, "name": f"Wall {f}.{k}", "inputs": {"path": [list(a), list(b)]}, "values": vals})
            hosted.append({"folder": WIN, "wall": idx, "at": 2.5, "name": f"Window {f}.{k}"})
            if k % 2 == 0 and outer_windows < 10:
                hosted.append({"folder": WIN, "wall": idx, "at": 4.0, "name": f"Window {f}.{k}b", "values": {"width": 0.6}})
                outer_windows += 1
        else:
            walls.append({"folder": STUD, "storey": f, "name": f"Partition {f}.{k}", "inputs": {"path": [list(a), list(b)]}, "values": {"top_offset": -0.29}})
            hosted.append({"folder": DOOR, "wall": idx, "at": 2.5, "name": f"Door {f}.{k}"})
    free.append({"folder": "library/templates/IfcSlab", "storey": f, "name": f"Slab {f}",
                 "inputs": {"boundary": [[0, 0], [cols * CELL, 0], [cols * CELL, rows * CELL], [0, rows * CELL]]}})
    for s in range(2):
        free.append({"folder": "library/objects/stair-straight", "storey": f, "name": f"Stair {f}.{s}",
                     "values": {"going_mode": "fixed", "going": 0.22}, "at": [1.0 + s * CELL, 2.0]})
json.dump({"name": "Tower", "storeys": [{"name": f"Level {f}", "elevation": f * H} for f in range(floors)],
           "walls": walls, "hosted": hosted, "free": free, "rooms": []}, open(out, "w"))
print(f"{len(walls)} walls, {sum(1 for h in hosted if 'door' in h['folder'])} doors, "
      f"{sum(1 for h in hosted if 'window' in h['folder'])} windows, "
      f"{sum(1 for x in free if 'stair' in x['folder'])} stairs")
