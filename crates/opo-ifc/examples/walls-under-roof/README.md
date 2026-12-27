# Walls with a sloped top under a hip roof

Four brick cavity walls in a square, each with a top face on a slope of 30 degrees (`top_face_on`,
one set falling outwards, the other inwards), under a hip roof. The corners are mitred, so each wall
outline has a vertex where it runs on past a join. Before opo-rs#475 that vertex made IfcOpenShell's
OpenCascade kernel return two of the four walls uncut (6 m high); the file was valid and the
engine's volumes were right. `ci/kernel_volumes.py` now reads these files with both kernels.

    opo exact square-a.json -o square-a.ifc
