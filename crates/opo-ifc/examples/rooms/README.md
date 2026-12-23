# Test rooms

Four small rooms made of library objects: a bathroom, a kitchen, an office and a stair hall with a
first-floor slab and a ceiling that leaves the stair opening out. CI writes each as IFC with
`house_ifc` and checks with `ci/overlaps_ifc.py` that no two elements share more than 100 cm3
(objects against walls, the floor, the ceiling and each other).

Wall outlets and switches use `recess_wall: true`, so their back boxes sit in a pocket of the wall
instead of inside it. The bath's waste pipe runs 5 cm into the floor on purpose (62 cm3, under the limit).

Plain layouts for drawings and sections of the same rooms are in the project files, not here.
