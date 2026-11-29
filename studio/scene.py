"""La scène du site de Vela : un navire sous la lune, sur une mer simulée.

Tout est construit par ce script (rien n'est fait à la main dans Blender) :

  blender -b -P scene.py -- --shot arrival --frame 1 --out out/test
  blender -b -P scene.py -- --shot arrival --frames 1-168 --out out/arrival/f

Ressources (CC0, Poly Haven) : voir fetch_assets.py.
"""
import argparse
import math
import pathlib
import sys

import bpy
from mathutils import Vector

HERE = pathlib.Path(__file__).resolve().parent
ASSETS = HERE / "assets"
FPS = 24
LOOP = 120          # images d'une boucle (5 s) ; le navire revient à sa place
BLEND = 24          # images en plus, fondues sur le début pour refermer la mer
SHIP_LENGTH = 38.0  # mètres, de la poupe au bout du beaupré

parser = argparse.ArgumentParser()
parser.add_argument("--shot", default="arrival")
parser.add_argument("--frame", type=int, default=1)
parser.add_argument("--frames", default="")
parser.add_argument("--samples", type=int, default=96)
parser.add_argument("--width", type=int, default=1920)
parser.add_argument("--height", type=int, default=1080)
parser.add_argument("--ocean", type=int, default=22, help="finesse de la mer")
parser.add_argument("--out", default=str(HERE / "out" / "test"))
parser.add_argument("--view", default="", help="vue de réglage : top, side")
parser.add_argument("--save", default="", help="enregistre aussi la scène (.blend)")
args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
args.out = str(pathlib.Path(args.out).resolve())

# Chaque plan : cap du navire, place de la caméra, de la lune, focale.
SHOTS = {
    # L'arrivée : le navire de trois quarts, à contre-jour, la lune sur sa
    # gauche ; la caméra regarde vers +Y, au ras de l'eau.
    "arrival": dict(
        heading=math.radians(215), camera=(-12.0, -84.0, 2.4), target=(-12.0, 0.0, 12.0), lens=35,
        moon_azimuth=math.radians(98), moon_altitude=math.radians(10.0), shift_x=0.0,
    ),
    # Le départ : le navire s'éloigne vers le reflet de la lune.
    "departure": dict(
        heading=math.radians(78), camera=(9.0, -74.0, 3.0), target=(9.0, 0.0, 11.5), lens=38,
        moon_azimuth=math.radians(82), moon_altitude=math.radians(8.5), shift_x=0.0,
    ),
    # Les mêmes scènes cadrées en hauteur, pour les téléphones (images fixes) :
    # la lune passe au-dessus des mâts.
    "arrival-portrait": dict(
        heading=math.radians(215), camera=(-2.5, -90.0, 2.4), target=(-2.5, 0.0, 17.5), lens=35,
        moon_azimuth=math.radians(97), moon_altitude=math.radians(27.0), shift_x=0.0,
    ),
    "departure-portrait": dict(
        heading=math.radians(80), camera=(2.0, -72.0, 3.0), target=(2.0, 0.0, 15.0), lens=35,
        moon_azimuth=math.radians(84), moon_altitude=math.radians(26.0), shift_x=0.0,
    ),
}
shot = SHOTS[args.shot]


def direction(azimuth, altitude):
    return Vector((math.cos(altitude) * math.cos(azimuth), math.cos(altitude) * math.sin(azimuth), math.sin(altitude)))


MOON = direction(shot["moon_azimuth"], shot["moon_altitude"])

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


# ---------- le navire ----------

def build_ship():
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=str(ASSETS / "ship_pinnace" / "ship_pinnace_4k.gltf"))
    parts = [o for o in bpy.data.objects if o not in before]
    meshes = [o for o in parts if o.type == "MESH"]
    bpy.context.view_layer.update()
    corners = [o.matrix_world @ Vector(c) for o in meshes for c in o.bound_box]
    low = Vector((min(c.x for c in corners), min(c.y for c in corners), min(c.z for c in corners)))
    high = Vector((max(c.x for c in corners), max(c.y for c in corners), max(c.z for c in corners)))
    size = high - low
    print("NAVIRE boîte", [round(v, 3) for v in low], [round(v, 3) for v in high], "parties", len(meshes))

    # Un pivot au milieu de la coque, à la flottaison, mis à l'échelle réelle.
    # Le modèle scanné est déjà à sa taille réelle, la flottaison à z = 0.
    scale = 1.0
    centre = (low + high) / 2
    waterline = 0.0
    inner = bpy.data.objects.new("navire.modele", None)
    scene.collection.objects.link(inner)
    for part in parts:
        if part.parent is None:
            part.parent = inner
    # L'avant du modèle regarde vers -Y : on le tourne pour qu'il regarde +X.
    inner.rotation_euler = (0, 0, math.pi / 2)
    inner.location = (centre.y, -centre.x, -waterline)
    ship = bpy.data.objects.new("navire", None)
    scene.collection.objects.link(ship)
    inner.parent = ship
    ship["forward"] = 0.0
    return ship, meshes


WATERLINE = 0.115  # part de la hauteur totale qui reste sous l'eau


def tune_ship_materials(meshes):
    """Les voiles laissent passer un peu de la lumière qui les frappe par derrière."""
    for material in {slot.material for o in meshes for slot in o.material_slots if slot.material}:
        if "sail" not in material.name.lower():
            continue
        tree = material.node_tree
        output = next(n for n in tree.nodes if n.type == "OUTPUT_MATERIAL")
        surface = output.inputs["Surface"].links[0].from_socket
        principled = next((n for n in tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        translucent = tree.nodes.new("ShaderNodeBsdfTranslucent")
        if principled and principled.inputs["Base Color"].links:
            tree.links.new(principled.inputs["Base Color"].links[0].from_socket, translucent.inputs["Color"])
        add = tree.nodes.new("ShaderNodeMixShader")
        add.inputs["Fac"].default_value = 0.28
        tree.links.new(surface, add.inputs[1])
        tree.links.new(translucent.outputs["BSDF"], add.inputs[2])
        # La découpe des voiles (alpha) reste appliquée après le mélange.
        if principled and principled.inputs["Alpha"].links:
            transparent = tree.nodes.new("ShaderNodeBsdfTransparent")
            cut = tree.nodes.new("ShaderNodeMixShader")
            tree.links.new(principled.inputs["Alpha"].links[0].from_socket, cut.inputs["Fac"])
            tree.links.new(transparent.outputs["BSDF"], cut.inputs[1])
            tree.links.new(add.outputs["Shader"], cut.inputs[2])
            tree.links.new(cut.outputs["Shader"], output.inputs["Surface"])
        else:
            tree.links.new(add.outputs["Shader"], output.inputs["Surface"])
        print("VOILES", material.name)


def animate_ship(ship):
    """Tangage, roulis et pilonnement lents, qui reviennent à zéro en fin de boucle."""
    heading = shot["heading"] - ship["forward"]
    for frame in range(0, LOOP + BLEND + 2):
        phase = 2 * math.pi * frame / LOOP
        ship.rotation_euler = (
            math.radians(1.6) * math.sin(phase + 0.6),        # roulis
            math.radians(0.9) * math.sin(phase),              # tangage
            heading,
        )
        ship.location = (0.0, 0.0, 0.16 * math.sin(phase + 1.9))
        ship.keyframe_insert("rotation_euler", frame=frame)
        ship.keyframe_insert("location", frame=frame)


# ---------- la mer ----------

def water_material():
    material = bpy.data.materials.new("mer")
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    output = tree.nodes.new("ShaderNodeOutputMaterial")
    water = tree.nodes.new("ShaderNodeBsdfPrincipled")
    water.inputs["Base Color"].default_value = (0.0015, 0.008, 0.014, 1)
    water.inputs["Roughness"].default_value = 0.022
    water.inputs["IOR"].default_value = 1.333
    foam = tree.nodes.new("ShaderNodeBsdfPrincipled")
    foam.inputs["Base Color"].default_value = (0.62, 0.68, 0.72, 1)
    foam.inputs["Roughness"].default_value = 0.6
    layer = tree.nodes.new("ShaderNodeAttribute")
    layer.attribute_name = "foam"
    # L'écume : seulement sur les crêtes, déchirée par un bruit fin.
    noise = tree.nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 1.4
    noise.inputs["Detail"].default_value = 8
    multiply = tree.nodes.new("ShaderNodeMath")
    multiply.operation = "MULTIPLY"
    ramp = tree.nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].position = 0.20
    ramp.color_ramp.elements[1].position = 0.62
    mix = tree.nodes.new("ShaderNodeMixShader")
    tree.links.new(layer.outputs["Fac"], multiply.inputs[0])
    tree.links.new(noise.outputs["Fac"], multiply.inputs[1])
    tree.links.new(multiply.outputs["Value"], ramp.inputs["Fac"])
    tree.links.new(ramp.outputs["Color"], mix.inputs["Fac"])
    tree.links.new(water.outputs["BSDF"], mix.inputs[1])
    tree.links.new(foam.outputs["BSDF"], mix.inputs[2])
    # De fines rides, que la simulation ne porte pas à cette taille.
    ripples = tree.nodes.new("ShaderNodeTexNoise")
    ripples.inputs["Scale"].default_value = 5.5
    ripples.inputs["Detail"].default_value = 9
    ripples.inputs["Roughness"].default_value = 0.6
    bump = tree.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.10
    bump.inputs["Distance"].default_value = 0.06
    tree.links.new(ripples.outputs["Fac"], bump.inputs["Height"])
    tree.links.new(bump.outputs["Normal"], water.inputs["Normal"])
    tree.links.new(mix.outputs["Shader"], output.inputs["Surface"])
    return material


def far_water_material():
    """Au large, plus de géométrie : seulement un relief dessiné."""
    material = bpy.data.materials.new("mer.large")
    material.use_nodes = True
    tree = material.node_tree
    water = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
    water.inputs["Base Color"].default_value = (0.0015, 0.008, 0.014, 1)
    water.inputs["Roughness"].default_value = 0.05
    water.inputs["IOR"].default_value = 1.333
    coordinates = tree.nodes.new("ShaderNodeTexCoord")
    waves = tree.nodes.new("ShaderNodeTexNoise")
    waves.inputs["Scale"].default_value = 0.12
    waves.inputs["Detail"].default_value = 9
    waves.inputs["Roughness"].default_value = 0.62
    bump = tree.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.55
    bump.inputs["Distance"].default_value = 1.2
    tree.links.new(coordinates.outputs["Object"], waves.inputs["Vector"])
    tree.links.new(waves.outputs["Fac"], bump.inputs["Height"])
    tree.links.new(bump.outputs["Normal"], water.inputs["Normal"])
    return material


def build_ocean():
    bpy.ops.mesh.primitive_plane_add(size=2)
    sea = bpy.context.object
    sea.name = "mer"
    ocean = sea.modifiers.new("ocean", "OCEAN")
    ocean.geometry_mode = "GENERATE"
    ocean.resolution = args.ocean
    ocean.viewport_resolution = args.ocean
    ocean.spatial_size = 160
    ocean.repeat_x = 5
    ocean.repeat_y = 5
    ocean.wave_scale = 1.15
    ocean.wave_scale_min = 0.01
    ocean.choppiness = 1.25
    ocean.wind_velocity = 9.0
    ocean.wave_alignment = 0.35
    ocean.wave_direction = math.radians(35)
    ocean.damping = 0.5
    ocean.depth = 400
    ocean.random_seed = 4
    ocean.use_normals = True
    ocean.use_foam = True
    ocean.foam_coverage = 0.0
    ocean.foam_layer_name = "foam"
    for frame in (0, LOOP * 2):
        ocean.time = frame / FPS * 0.85
        ocean.keyframe_insert("time", frame=frame)
    for curve in action_curves(sea):
        for point in curve.keyframe_points:
            point.interpolation = "LINEAR"
    sea.location = (-400, -400, 0)   # la mer générée part de son coin
    sea.data.materials.append(water_material())
    for polygon in sea.data.polygons:
        polygon.use_smooth = True

    bpy.ops.mesh.primitive_plane_add(size=60000, location=(0, 0, -0.35))
    far = bpy.context.object
    far.name = "mer.large"
    far.data.materials.append(far_water_material())
    return sea


def action_curves(obj):
    action = obj.animation_data.action if obj.animation_data else None
    if action is None:
        return []
    try:
        return list(action.fcurves)
    except AttributeError:   # Blender 5 : les courbes sont rangées par calque
        return [curve for layer in action.layers for strip in layer.strips for bag in strip.channelbags for curve in bag.fcurves]


# ---------- le ciel ----------

def build_sky():
    world = bpy.data.worlds.new("ciel")
    scene.world = world
    world.use_nodes = True
    tree = world.node_tree
    tree.nodes.clear()
    output = tree.nodes.new("ShaderNodeOutputWorld")
    background = tree.nodes.new("ShaderNodeBackground")
    view = tree.nodes.new("ShaderNodeTexCoord")
    separate = tree.nodes.new("ShaderNodeSeparateXYZ")
    tree.links.new(view.outputs["Generated"], separate.inputs["Vector"])

    # Du zénith bleu nuit à la brume plus claire de l'horizon.
    gradient = tree.nodes.new("ShaderNodeValToRGB")
    gradient.color_ramp.interpolation = "EASE"
    stops = gradient.color_ramp.elements
    stops[0].position, stops[0].color = 0.0, (0.030, 0.048, 0.076, 1)
    stops[1].position, stops[1].color = 0.55, (0.0022, 0.0045, 0.012, 1)
    middle = stops.new(0.10)
    middle.color = (0.0085, 0.016, 0.033, 1)
    tree.links.new(separate.outputs["Z"], gradient.inputs["Fac"])

    # Le halo que la lune met dans l'air autour d'elle.
    moon = tree.nodes.new("ShaderNodeVectorMath")
    moon.operation = "DOT_PRODUCT"
    moon.inputs[1].default_value = MOON
    normal = tree.nodes.new("ShaderNodeVectorMath")
    normal.operation = "NORMALIZE"
    tree.links.new(view.outputs["Generated"], normal.inputs[0])
    tree.links.new(normal.outputs["Vector"], moon.inputs[0])
    clamp = tree.nodes.new("ShaderNodeClamp")
    tree.links.new(moon.outputs["Value"], clamp.inputs["Value"])

    def lobe(power, strength):
        node = tree.nodes.new("ShaderNodeMath")
        node.operation = "POWER"
        node.inputs[1].default_value = power
        tree.links.new(clamp.outputs["Result"], node.inputs[0])
        scale = tree.nodes.new("ShaderNodeMath")
        scale.operation = "MULTIPLY"
        scale.inputs[1].default_value = strength
        tree.links.new(node.outputs["Value"], scale.inputs[0])
        return scale

    halo = None
    for power, strength in ((9, 0.010), (70, 0.022), (500, 0.07), (3500, 0.30)):
        part = lobe(power, strength)
        if halo is None:
            halo = part
        else:
            total = tree.nodes.new("ShaderNodeMath")
            total.operation = "ADD"
            tree.links.new(halo.outputs["Value"], total.inputs[0])
            tree.links.new(part.outputs["Value"], total.inputs[1])
            halo = total
    halo_color = tree.nodes.new("ShaderNodeMixRGB")
    halo_color.blend_type = "MULTIPLY"
    halo_color.inputs["Fac"].default_value = 1.0
    halo_color.inputs[1].default_value = (0.62, 0.78, 1.0, 1)
    tree.links.new(halo.outputs["Value"], halo_color.inputs[2])

    # Les étoiles : des points fins, plus rares près de l'horizon et de la lune.
    cells = tree.nodes.new("ShaderNodeTexVoronoi")
    cells.feature = "F1"
    cells.inputs["Scale"].default_value = 330
    tree.links.new(normal.outputs["Vector"], cells.inputs["Vector"])
    point = tree.nodes.new("ShaderNodeMapRange")
    point.inputs["From Min"].default_value = 0.0
    point.inputs["From Max"].default_value = 0.055
    point.inputs["To Min"].default_value = 1.0
    point.inputs["To Max"].default_value = 0.0
    tree.links.new(cells.outputs["Distance"], point.inputs["Value"])
    sharp = tree.nodes.new("ShaderNodeMath")
    sharp.operation = "POWER"
    sharp.inputs[1].default_value = 3.0
    tree.links.new(point.outputs["Result"], sharp.inputs[0])
    magnitude = tree.nodes.new("ShaderNodeSeparateColor")
    tree.links.new(cells.outputs["Color"], magnitude.inputs["Color"])
    rare = tree.nodes.new("ShaderNodeMath")       # la plupart des étoiles sont faibles
    rare.operation = "POWER"
    rare.inputs[1].default_value = 4.5
    tree.links.new(magnitude.outputs["Red"], rare.inputs[0])
    low = tree.nodes.new("ShaderNodeMapRange")    # éteintes dans la brume basse
    low.inputs["From Min"].default_value = 0.03
    low.inputs["From Max"].default_value = 0.30
    tree.links.new(separate.outputs["Z"], low.inputs["Value"])
    stars = tree.nodes.new("ShaderNodeMath")
    stars.operation = "MULTIPLY"
    tree.links.new(sharp.outputs["Value"], stars.inputs[0])
    tree.links.new(rare.outputs["Value"], stars.inputs[1])
    stars_low = tree.nodes.new("ShaderNodeMath")
    stars_low.operation = "MULTIPLY"
    tree.links.new(stars.outputs["Value"], stars_low.inputs[0])
    tree.links.new(low.outputs["Result"], stars_low.inputs[1])
    stars_gain = tree.nodes.new("ShaderNodeMath")
    stars_gain.operation = "MULTIPLY"
    stars_gain.inputs[1].default_value = 9.0
    tree.links.new(stars_low.outputs["Value"], stars_gain.inputs[0])

    sky = tree.nodes.new("ShaderNodeMixRGB")
    sky.blend_type = "ADD"
    sky.inputs["Fac"].default_value = 1.0
    tree.links.new(gradient.outputs["Color"], sky.inputs[1])
    tree.links.new(halo_color.outputs["Color"], sky.inputs[2])
    with_stars = tree.nodes.new("ShaderNodeMixRGB")
    with_stars.blend_type = "ADD"
    with_stars.inputs["Fac"].default_value = 1.0
    tree.links.new(sky.outputs["Color"], with_stars.inputs[1])
    tree.links.new(stars_gain.outputs["Value"], with_stars.inputs[2])

    # Les étoiles ne se voient que de la caméra : elles n'éclairent rien.
    path = tree.nodes.new("ShaderNodeLightPath")
    pick = tree.nodes.new("ShaderNodeMixRGB")
    tree.links.new(path.outputs["Is Camera Ray"], pick.inputs["Fac"])
    tree.links.new(sky.outputs["Color"], pick.inputs[1])
    tree.links.new(with_stars.outputs["Color"], pick.inputs[2])
    tree.links.new(pick.outputs["Color"], background.inputs["Color"])
    background.inputs["Strength"].default_value = 1.0
    tree.links.new(background.outputs["Background"], output.inputs["Surface"])


def build_moon():
    light = bpy.data.lights.new("lune", "SUN")
    light.energy = 0.55
    light.color = (0.74, 0.85, 1.0)
    light.angle = math.radians(1.2)
    lamp = bpy.data.objects.new("lune", light)
    scene.collection.objects.link(lamp)
    lamp.rotation_euler = (-MOON).to_track_quat("-Z", "Y").to_euler()

    # Le disque lui-même, très loin, avec sa vraie surface.
    distance = 9000.0
    bpy.ops.mesh.primitive_uv_sphere_add(segments=96, ring_count=48, radius=distance * math.tan(math.radians(0.95)), location=MOON * distance)
    disc = bpy.context.object
    disc.name = "lune.disque"
    for polygon in disc.data.polygons:
        polygon.use_smooth = True
    disc.rotation_euler = (math.radians(12), math.radians(-18), shot["moon_azimuth"] + math.radians(200))
    material = bpy.data.materials.new("lune")
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    output = tree.nodes.new("ShaderNodeOutputMaterial")
    emission = tree.nodes.new("ShaderNodeEmission")
    emission.inputs["Strength"].default_value = 2.6
    texture_path = ASSETS / "moon" / "lroc_color_poles_2k.jpg"
    if texture_path.exists():
        image = tree.nodes.new("ShaderNodeTexImage")
        image.image = bpy.data.images.load(str(texture_path))
        tint = tree.nodes.new("ShaderNodeMixRGB")
        tint.blend_type = "MULTIPLY"
        tint.inputs["Fac"].default_value = 1.0
        tint.inputs[2].default_value = (0.86, 0.93, 1.0, 1)
        tree.links.new(image.outputs["Color"], tint.inputs[1])
        tree.links.new(tint.outputs["Color"], emission.inputs["Color"])
    else:
        maria = tree.nodes.new("ShaderNodeTexNoise")
        maria.inputs["Scale"].default_value = 1.7
        maria.inputs["Detail"].default_value = 5
        maria.inputs["Roughness"].default_value = 0.55
        shade = tree.nodes.new("ShaderNodeValToRGB")
        shade.color_ramp.elements[0].position, shade.color_ramp.elements[0].color = 0.42, (0.20, 0.23, 0.28, 1)
        shade.color_ramp.elements[1].position, shade.color_ramp.elements[1].color = 0.62, (0.90, 0.95, 1.0, 1)
        coordinates = tree.nodes.new("ShaderNodeTexCoord")
        tree.links.new(coordinates.outputs["Object"], maria.inputs["Vector"])
        maria.inputs["Scale"].default_value = 1.7 / (distance * math.tan(math.radians(0.95)))
        tree.links.new(maria.outputs["Fac"], shade.inputs["Fac"])
        tree.links.new(shade.outputs["Color"], emission.inputs["Color"])
    tree.links.new(emission.outputs["Emission"], output.inputs["Surface"])
    disc.data.materials.append(material)
    disc.visible_shadow = False
    disc.visible_diffuse = False


def build_fill():
    """Sans elle le navire à contre-jour n'est qu'une découpe noire."""
    light = bpy.data.lights.new("ciel.appoint", "AREA")
    light.shape = "RECTANGLE"
    light.size, light.size_y = 140, 70
    light.energy = FILL_POWER
    light.color = (0.62, 0.76, 1.0)
    lamp = bpy.data.objects.new("ciel.appoint", light)
    scene.collection.objects.link(lamp)
    camera = Vector(shot["camera"])
    lamp.location = camera + Vector((-40.0, -30.0, 55.0))
    lamp.rotation_euler = (Vector((0, 0, 8)) - lamp.location).to_track_quat("-Z", "Y").to_euler()
    lamp.visible_camera = False
    # Elle n'éclaire que le navire : sur l'eau, ce grand panneau se refléterait
    # en rubans blancs.
    only = bpy.data.collections.new("navire.eclaire")
    scene.collection.children.link(only)
    for mesh in ship_meshes:
        only.objects.link(mesh)
    lamp.light_linking.receiver_collection = only


FILL_POWER = 90000.0


def build_lantern(ship):
    """Les deux lanternes de poupe : la seule lumière chaude de la scène."""
    glow = bpy.data.materials.new("lanterne")
    glow.use_nodes = True
    tree = glow.node_tree
    tree.nodes.clear()
    output = tree.nodes.new("ShaderNodeOutputMaterial")
    emission = tree.nodes.new("ShaderNodeEmission")
    emission.inputs["Color"].default_value = (1.0, 0.50, 0.16, 1)
    emission.inputs["Strength"].default_value = LANTERN_GLOW
    tree.links.new(emission.outputs["Emission"], output.inputs["Surface"])
    for index, place in enumerate(LANTERNS):
        light = bpy.data.lights.new(f"lanterne.{index}", "POINT")
        light.energy = LANTERN_POWER
        light.color = (1.0, 0.56, 0.20)
        light.shadow_soft_size = 0.12
        light.use_shadow = False   # sinon la lanterne opaque garde toute sa lumière
        lamp = bpy.data.objects.new(f"lanterne.{index}", light)
        scene.collection.objects.link(lamp)
        lamp.parent = ship
        lamp.location = place
        # La flamme elle-même, que l'on voit de loin.
        # Les vitres du modèle sont opaques : un corps lumineux, à la forme de
        # la lanterne, prend leur place derrière les montants.
        bpy.ops.mesh.primitive_cone_add(vertices=4, radius1=LANTERN_BOTTOM * math.sqrt(2), radius2=LANTERN_TOP * math.sqrt(2),
                                        depth=LANTERN_HEIGHT, location=place, rotation=(0, 0, math.pi / 4))
        flame = bpy.context.object
        flame.name = f"flamme.{index}"
        flame.parent = ship
        flame.data.materials.append(glow)
        flame.visible_shadow = False


def build_windows(ship):
    """Les vitres du modèle sont peintes : de petits carreaux lumineux, posés
    juste devant, les allument (quatre carreaux par fenêtre, les croisillons
    restent sombres)."""
    material = bpy.data.materials.new("fenetres")
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    output = tree.nodes.new("ShaderNodeOutputMaterial")
    emission = tree.nodes.new("ShaderNodeEmission")
    emission.inputs["Color"].default_value = (1.0, 0.55, 0.20, 1)
    emission.inputs["Strength"].default_value = WINDOW_GLOW
    tree.links.new(emission.outputs["Emission"], output.inputs["Surface"])
    rake = math.atan(WINDOW_RAKE)
    for y, z, width, height in WINDOWS:
        x = WINDOW_X0 - (z - 5.0) * WINDOW_RAKE
        for column in (-1, 1):
            for row in (-1, 1):
                pane_w, pane_h = width / 2 - 0.035, height / 2 - 0.035
                bpy.ops.mesh.primitive_plane_add(size=1, location=(x - row * height / 4 * WINDOW_RAKE, y + column * width / 4, z + row * height / 4))
                pane = bpy.context.object
                pane.name = "carreau"
                pane.scale = (pane_h, pane_w, 1)
                pane.rotation_euler = (0, -(math.pi / 2 + rake), 0)   # face vers l'arrière, inclinée comme le tableau
                pane.parent = ship
                pane.data.materials.append(material)
                pane.visible_shadow = False


# (y, z, largeur, hauteur) de chaque fenêtre du tableau arrière, relevés sur la vue de poupe.
WINDOWS = (
    (-1.74, 6.64, 0.50, 0.74), (-0.70, 6.64, 0.50, 0.74), (0.70, 6.64, 0.50, 0.74), (1.74, 6.64, 0.50, 0.74),
    (-2.25, 5.06, 0.80, 0.84), (-0.83, 5.06, 0.80, 0.84), (0.83, 5.06, 0.80, 0.84), (2.25, 5.06, 0.80, 0.84),
)
WINDOW_X0 = -18.05     # x du tableau arrière à z = 5, un peu en retrait derrière
WINDOW_RAKE = 0.12     # le tableau penche vers l'arrière en montant
WINDOW_GLOW = 2.2

# Dans le repère du navire : x vers l'avant, z au-dessus de la flottaison.
LANTERNS = ((-18.4, 1.76, 9.72), (-18.4, -1.76, 9.72))
LANTERN_BOTTOM, LANTERN_TOP, LANTERN_HEIGHT = 0.212, 0.288, 0.60   # demi-largeurs et hauteur du corps vitré
LANTERN_POWER = 300.0
LANTERN_GLOW = 14.0


# ---------- la caméra et le rendu ----------

def build_camera():
    data = bpy.data.cameras.new("camera")
    data.lens = shot["lens"]
    data.sensor_width = 36
    data.shift_x = shot["shift_x"]
    data.clip_start, data.clip_end = 0.3, 40000
    camera = bpy.data.objects.new("camera", data)
    scene.collection.objects.link(camera)
    camera.location = shot["camera"]
    look = Vector(shot["target"]) - Vector(shot["camera"])
    camera.rotation_euler = look.to_track_quat("-Z", "Y").to_euler()
    scene.camera = camera


def setup_render():
    scene.render.engine = "CYCLES"
    preferences = bpy.context.preferences.addons["cycles"].preferences
    preferences.compute_device_type = "OPTIX"
    try:
        preferences.refresh_devices()
    except Exception:
        preferences.get_devices()
    for device in preferences.devices:
        device.use = device.type == "OPTIX"
    cycles = scene.cycles
    cycles.device = "GPU"
    cycles.samples = args.samples
    cycles.use_adaptive_sampling = True
    cycles.adaptive_threshold = 0.012
    cycles.use_denoising = True
    cycles.denoiser = "OPTIX"
    cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
    cycles.max_bounces = 6
    cycles.diffuse_bounces = 2
    cycles.glossy_bounces = 4
    cycles.transmission_bounces = 4
    cycles.transparent_max_bounces = 16
    cycles.caustics_reflective = False
    cycles.caustics_refractive = False
    cycles.sample_clamp_indirect = 6.0
    cycles.seed = 11

    render = scene.render
    render.resolution_x, render.resolution_y, render.resolution_percentage = args.width, args.height, 100
    render.fps = FPS
    render.use_persistent_data = True
    # Sortie linéaire en haute dynamique : l'éblouissement, le contraste,
    # l'étalonnage et le grain se font ensuite dans finish.py.
    render.image_settings.file_format = "OPEN_EXR"
    render.image_settings.color_mode = "RGB"
    render.image_settings.color_depth = "16"
    render.image_settings.exr_codec = "ZIP"
    scene.view_settings.view_transform = "AgX"
    scene.view_settings.look = "AgX - Medium High Contrast"
    scene.view_settings.exposure = 1.1
    scene.frame_start, scene.frame_end = 1, LOOP * 2


ship, ship_meshes = build_ship()
tune_ship_materials(ship_meshes)
animate_ship(ship)
build_lantern(ship)
build_windows(ship)
build_fill()
build_ocean()
build_sky()
build_moon()
build_camera()
setup_render()

if args.view:
    # Vue de réglage : le navire seul, de côté ou de dessus, en plein jour,
    # avec une règle (un cube tous les 5 m le long de la coque).
    ship.animation_data_clear()
    ship.rotation_euler = (0, 0, 0)
    ship.location = (0, 0, 0)
    for name in ("mer", "mer.large", "lune.disque"):
        bpy.data.objects[name].hide_render = True
    day = bpy.data.worlds.new("jour")
    day.use_nodes = True
    day.node_tree.nodes["Background"].inputs["Color"].default_value = (0.8, 0.8, 0.8, 1)
    scene.world = day
    bpy.data.lights["lune"].energy = 3.0
    bpy.data.objects["lune"].rotation_euler = (math.radians(50), 0, math.radians(30))
    for step in range(-4, 5):
        bpy.ops.mesh.primitive_cube_add(size=0.5 if step else 1.2, location=(step * 5, 0, 0))
        bpy.ops.mesh.primitive_cube_add(size=0.5, location=(step * 5, -8, 0))
    data = scene.camera.data
    data.type = "ORTHO"
    data.ortho_scale = 48
    if args.view == "side":
        scene.camera.location = (0, -200, 14)
        scene.camera.rotation_euler = (math.radians(90), 0, 0)
    elif args.view == "lantern":
        data.type = "PERSP"
        data.lens = 60
        scene.camera.location = (-22.5, 4.2, 10.6)
        look = Vector((-18.4, 1.76, 9.8)) - Vector(scene.camera.location)
        scene.camera.rotation_euler = look.to_track_quat("-Z", "Y").to_euler()
        for o in bpy.data.objects:
            if o.type == "MESH" and o.name.startswith("Cube"):
                o.hide_render = True
    elif args.view == "quarter":
        data.type = "PERSP"
        data.lens = 50
        scene.camera.location = (-34.0, -12.0, 8.0)
        look = Vector((-18.0, 0.0, 6.5)) - Vector(scene.camera.location)
        scene.camera.rotation_euler = look.to_track_quat("-Z", "Y").to_euler()
    elif args.view == "stern":
        data.ortho_scale = 24
        scene.camera.location = (-200, 0, 7)
        scene.camera.rotation_euler = (math.radians(90), 0, math.radians(-90))
    else:
        scene.camera.location = (0, 0, 200)
        scene.camera.rotation_euler = (0, 0, 0)
    scene.view_settings.exposure = -1.0
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_depth = "8"

if args.save:
    bpy.ops.wm.save_as_mainfile(filepath=args.save)

if args.frames:
    first, last = (int(v) for v in args.frames.split("-"))
    for frame in range(first, last + 1):
        target = pathlib.Path(f"{args.out}{frame:04d}.exr")
        if target.exists():
            continue   # reprise après une interruption
        scene.frame_set(frame)
        scene.render.filepath = str(target)
        bpy.ops.render.render(write_still=True)
        print("IMAGE", frame, flush=True)
else:
    scene.frame_set(args.frame)
    scene.render.filepath = args.out + (".png" if args.view else ".exr")
    bpy.ops.render.render(write_still=True)
print("FINI")
