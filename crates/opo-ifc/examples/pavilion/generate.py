"""Generates pavilion.json, the example pavilion (the committed file is its output)."""
import json, math, os
from shapely.geometry import Polygon, box
FAST=os.environ.get("FAST")=="1"
THETA=float(os.environ.get("THETA","20"))
R=1.0                     # eaves overhang = radius of the rounded roof corners
E=7.2                     # roof boundary elevation
TOP_PATH = E + R*math.tan(math.radians(30)) - 0.4216   # underside of the roof over the wall paths
G=3.6                     # gallery level
LOW_TOP=3.9               # top of the low flat roofs (underside 3.61)
V=[(0,3),(0,7),(3,10),(15,10),(15,0),(3,0)]   # hall wall paths, clockwise (brick outside)
names=["West wall","North-west wall","North wall","East wall","South wall","South-west wall"]
def r(x): return [round(v,4) for v in x]
def pts(poly): return [r(p) for p in list(poly.exterior.coords)[:-1]]
BRICK="library/objects/wall-brick-cavity"
walls=[]
for i in range(6):
    a,b=V[i],V[(i+1)%6]
    walls.append({"folder":BRICK,"storey":0,"name":names[i],"spans":[0,1],
      "inputs":{"path":[list(a),list(b)]},
      "values":{"is_external":True,"top_mode":"unconnected","unconnected_height":9.0,
                "top_face_on":True,"top_face_height":round(TOP_PATH,4),
                "top_face_slope_along":0.0,"top_face_slope_across":-30.0}})
# the rotunda: a closed round wall, one storey, under a flat roof, joined to the hall by a covered link
CX,CY,RF=22.5,5.0,5.0
walls.append({"folder":BRICK,"storey":0,"name":"Rotunda wall",
  "inputs":{"path":{"type":"path","closed":True,"segments":[{"arc":{"start":[CX+RF,CY],"end":[CX+RF,CY],"center":[CX,CY],"ccw":False}}]}},
  "values":{"is_external":True,"top_mode":"unconnected","unconnected_height":round(LOW_TOP-0.29,4)}})
# the covered link gets side walls, each ending on the core line of the hall's east wall and of the round wall
_dx=math.sqrt(5.0**2-1.6**2)
for nm,(a,b) in () if os.environ.get("SIDEWALLS")=="0" else (("Link wall south",((CX-_dx,3.4),(15.0,3.4))),("Link wall north",((15.0,6.6),(CX-_dx,6.6)))):
    walls.append({"folder":BRICK,"storey":0,"name":nm,"inputs":{"path":[list(a),list(b)]},
      "values":{"is_external":True,"top_mode":"unconnected","unconnected_height":round(LOW_TOP-0.29,4)}})
hosted=[]
def host(folder,wall,at,name,h=0.0,values=None):
    if FAST and values:
        values={k:v for k,v in values.items() if k not in("outline_mode","top_shape","arch_rise")}
    d={"folder":folder,"wall":wall,"at":round(at,4),"name":name}
    if h: d["height"]=h
    if values: d["values"]=values
    hosted.append(d)
CAS="library/objects/window-casement"; DD="library/objects/door-double-swing"; DS="library/objects/door-single-swing"
arch={"outline_mode":"arch","width":1.0,"height":2.0,"arch_rise":0.5,"sill_height":0.0}
rnd={"outline_mode":"round","width":1.2,"height":1.2,"sill_height":0.0,"interior_sill":False,"exterior_sill":False}   # a round window has no straight sill board
host(DD,3,5.0,"Link door",0.0,{"top_shape":"arch","arch_rise":0.4,"flip":{"y":"back"}})
C=2*math.pi*RF
host(DD,6,C/2,"Rotunda link door",0.0,{"top_shape":"arch","arch_rise":0.4,"flip":{"y":"back"}})
host(DD,6,0.75*C,"Entrance door",0.0,{"top_shape":"arch","arch_rise":0.4})
for k,at in enumerate((0.1*C,0.2*C,0.4*C,0.6*C,0.9*C)):
    host(CAS,6,at,f"Rotunda round window {k+1}",1.2,rnd)
host(CAS,6,0.35*C-3.5+3.5,"Rotunda arched window",0.9,arch) if False else None
for k,at in enumerate((3.0,6.0,9.0)): host(CAS,4,at,f"South arched window {k+1}",0.9,arch)
for k,at in enumerate((3.0,6.0,9.0)): host(CAS,2,at,f"North arched window {k+1}",0.9,arch)
host(CAS,4,9.5,"Gallery window south",G+0.9,arch)
host(CAS,2,6.0,"Gallery window north",G+0.9,arch)
host(CAS,0,2.0,"West round window",G+0.9,{"outline_mode":"round","width":1.6,"height":1.6,"sill_height":0.0})
host(DS,1,2.12,"Fire exit",0.0)
host(CAS,5,2.12,"South-west arched window",0.9,arch)
free=[]
SLAB="library/templates/IfcSlab"
def circle(r_): return {"start":[CX+r_,CY],"segments":[{"arc":{"through":[CX,CY-r_],"to":[CX-r_,CY]}},{"arc":{"through":[CX,CY+r_],"to":[CX+r_,CY]}}],"closed":True}
LIFT=(4.6,8.137)
lift_hole=[[3.55,7.55],[5.65,7.55],[5.65,9.937],[3.55,9.937]]
hall_out=Polygon(V).buffer(0.187,join_style=2)
free.append({"folder":SLAB,"inputs":{"boundary":pts(hall_out),"holes":[lift_hole]},"storey":0,"name":"Hall ground slab"})
free.append({"folder":SLAB,"inputs":{"boundary":circle(RF+0.187)},"storey":0,"name":"Rotunda ground slab"})
free.append({"folder":SLAB,"inputs":{"boundary":circle(RF+0.25)},"storey":0,"level":LOW_TOP,"height":LOW_TOP,"values":{"predefined_type":"ROOF"},"name":"Rotunda roof slab"})
# the covered link between the hall's east wall and the rotunda, cut to the round slabs
from shapely.geometry import Point
def disc(r_): return Point(CX,CY).buffer(r_,quad_segs=256)
def link(r_):
    poly=box(15.25,3.4,17.6,6.6).difference(disc(r_))
    return pts(poly)
free.append({"folder":SLAB,"inputs":{"boundary":link(RF+0.187)},"storey":0,"name":"Link floor"})
free.append({"folder":SLAB,"inputs":{"boundary":link(RF+0.25)},"storey":0,"level":LOW_TOP,"height":LOW_TOP,"values":{"predefined_type":"ROOF"},"name":"Link roof"})
inner=Polygon(V).buffer(-0.063,join_style=2)
gal=inner.intersection(box(-1,-1,7.5,11))
SX,SY,SR=2.6,3.0,0.93
circ=[[round(SX+SR*math.cos(2*math.pi*k/48),4),round(SY+SR*math.sin(2*math.pi*k/48),4)] for k in range(48)]
free.append({"folder":SLAB,"inputs":{"boundary":pts(gal.difference(box(3.55,7.55,5.65,11))),"holes":[circ]},"storey":1,"level":G,"name":"Gallery slab"})
rb=Polygon(V).buffer(R,join_style=2)
free.append({"folder":"library/objects/roof-pitched","inputs":{"boundary":pts(rb)},"values":{"form":"hip","slope_mode":"angle","slope":30.0,"corner_radius":R},"storey":1,"level":E,"height":E-G,"name":"Roof"})
free.append({"folder":"library/objects/transport-lift","storey":0,"at":list(LIFT),"rotation":0,"name":"Lift",
  "values":{"stops":2,"level_height":G,"shaft_walls":True}})
free.append({"folder":"library/objects/stair-spiral","storey":0,"at":[SX,SY],"name":"Spiral stair",
  "values":{"rise_mode":"value","rise_value":G,"outer_diameter":1.8,"balusters":True}})
gp=[[round(SX+(SR+0.04)*math.cos(math.radians(a)),4),round(SY+(SR+0.04)*math.sin(math.radians(a)),4),0.0] for a in range(135,135+270+1,15)]
free.append({"folder":"library/objects/railing-guard","storey":1,"name":"Guard, stair hole","inputs":{"path":gp}})
free.append({"folder":"library/objects/railing-guard","storey":1,"name":"Guard, gallery edge","inputs":{"path":[[7.4,0.2,0.0],[7.4,9.8,0.0]]}})
for k,y in enumerate((2.0,5.0,8.0)):
    free.append({"folder":"library/objects/structure-column","storey":0,"name":f"Gallery column {k+1}",
      "inputs":{"path":[[7.2,y,0.0],[7.2,y,G-0.29-0.5]]}})
free.append({"folder":"library/objects/structure-beam","storey":0,"name":"Gallery edge beam",
  "inputs":{"path":[[7.2,0.063,G-0.29],[7.2,9.937,G-0.29]]},"values":{"justification_v":"top"}})
n=72; ri=RF-0.063
cp=[[round(CX+ri*math.cos(2*math.pi*k/n),4),round(CY+ri*math.sin(2*math.pi*k/n),4)] for k in range(n)]
free.append({"folder":"library/objects/covering-suspended-ceiling","storey":0,"level":0.0,"name":"Rotunda ceiling",
  "inputs":{"boundary":cp},"values":{"height":3.0,"soffit_height":LOW_TOP-0.29}})
CEIL=len(free)-1
area_hosted=[]
rooms=[{"name":"G01","long_name":"Hall","storey":0,"outline":pts(inner),"holes":[lift_hole]},
 {"name":"G02","long_name":"Rotunda","storey":0,"outline":cp},
 {"name":"F01","long_name":"Gallery","storey":1,"outline":pts(gal.difference(box(3.55,7.55,5.65,11))),"holes":[circ]}]
_c,_s=math.cos(math.radians(THETA)),math.sin(math.radians(THETA))
def R2(p):
    x,y=p[0]-8.0,p[1]-5.0
    return [round(8.0+_c*x-_s*y,5),round(5.0+_s*x+_c*y,5)]+list(p[2:])
def Rg(v):
    if isinstance(v,dict):
        o=dict(v)
        if "start" in o: o["start"]=R2(o["start"])
        if "segments" in o and any("start" in list(sg.values())[0] for sg in o["segments"]):
            o["segments"]=[{k:{**vv,"start":R2(vv["start"]),"end":R2(vv["end"]),"center":R2(vv["center"])}} for sg in o["segments"] for k,vv in sg.items()]
            return o
        if "segments" in o:
            segs=[]
            for sg in o["segments"]:
                (k,vv),=sg.items(); vv=dict(vv)
                for key in("to","through"):
                    if key in vv: vv[key]=R2(vv[key])
                segs.append({k:vv})
            o["segments"]=segs
        return o
    return [R2(p) for p in v]
if THETA:
    for w in walls: w["inputs"]["path"]=Rg(w["inputs"]["path"])
    for f in free:
        i=f.get("inputs",{})
        for k in("boundary","path","outline"):
            if k in i: i[k]=Rg(i[k])
        if "holes" in i: i["holes"]=[Rg(h) for h in i["holes"]]
        if "at" in f: f["at"]=R2(f["at"])
        if "rotation" in f: f["rotation"]=f["rotation"]+THETA
    for rr in rooms:
        rr["outline"]=Rg(rr["outline"])
        if "holes" in rr: rr["holes"]=[Rg(h) for h in rr["holes"]]

# Where the wall meets a rounded roof corner the roof underside is a cone about the corner's wall
# vertex (proposal 0041): z = TOP_PATH - tan(30 deg) * r. Each wall takes the space above the cone
# over the turn of the corner, as a wedge of a cone in its solids list (proposal 0047, stage 4), so the
# wall ends on the true roof underside instead of poking up to 18 cm into it.
def _loop(pts):
    out=[]
    for a,b in zip(pts,pts[1:]+pts[:1]):
        ln=math.dist(a,b); out.append({"degree":1,"knots":[0.0,0.0,ln,ln],"points":[a,b],"weights":[1.0,1.0]})
    return out
def cone_wedge(v,n_start,turn):
    # The cone touches each wall's top face along the line square to the wall at the corner; the
    # wedge reaches 0.2 degrees past it on both sides so the two surfaces cross instead of touch.
    pad=0.2; turn+=2*pad; c,sn=math.cos(math.radians(pad)),math.sin(math.radians(pad))
    ux,uy=n_start[0]*c+n_start[1]*sn,-n_start[0]*sn+n_start[1]*c; k=math.tan(math.radians(30)); rm=R+0.2
    P=lambda rr,z:[round(v[0]+rr*ux,5),round(v[1]+rr*uy,5),round(z,5)]
    prof=[P(0,TOP_PATH),P(rm,TOP_PATH-k*rm),P(rm,E+3),P(0,E+3)]
    return {"op":"subtract","solid":{"kind":"revolution","outer":_loop(prof),"holes":[],
            "center":[round(v[0],5),round(v[1],5),0.0],"axis":[0.0,0.0,1.0],"angle":round(turn,6),"rise":0.0}}
if not os.environ.get("NOCONE"):
    P6=[w["inputs"]["path"] for w in walls[:6]]
    for i in range(6):
        pa,pb=P6[i-1],P6[i]
        d0=(pa[1][0]-pa[0][0],pa[1][1]-pa[0][1]); d1=(pb[1][0]-pb[0][0],pb[1][1]-pb[0][1])
        nrm=lambda d:(-d[1]/math.hypot(*d),d[0]/math.hypot(*d))
        n0,n1=nrm(d0),nrm(d1)
        turn=math.degrees(math.acos(max(-1,min(1,n0[0]*n1[0]+n0[1]*n1[1]))))
        wedge=cone_wedge(pb[0],n1,turn)
        for w in (walls[(i-1)%6],walls[i]): w["values"].setdefault("solids",[]).append(wedge)
# Objects in the rotunda's suspended ceiling (proposal 0048): a downlight, a diffuser and a
# concealed sprinkler, placed in the rotated plan like the ceiling itself.
for nm,fo,xy,vals in (("Rotunda downlight","light-fixture",(21.0,5.0),{"kind":"downlight"}),
                      ("Rotunda diffuser","air-terminal",(24.0,5.0),{"kind":"diffuser"}),
                      ("Rotunda sprinkler","fire-sprinkler-head",(22.5,7.5),{"kind":"concealed"})):
    area_hosted.append({"folder":"library/objects/"+fo,"name":nm,"host":CEIL,"at":R2(list(xy)) if THETA else list(xy),"values":vals})
json.dump({"name":"Pavilion","storeys":[{"name":"Ground","elevation":0.0},{"name":"Gallery","elevation":G}],
           "walls":walls,"hosted":hosted,"free":free,"area_hosted":area_hosted,"rooms":rooms},open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'pavilion.json'),'w'),indent=1)
print("walls",len(walls),"hosted",len(hosted),"free",len(free))
