"""The lit arena's town as an Unreal 5.8 project's content, built headless by rebuild.ps1:

    UnrealEditor-Cmd.exe <project>/LitArena.uproject -run=pythonscript -script=build_town.py
        -EnablePlugins=PythonScriptPlugin,SequencerScripting,EditorScriptingUtilities -nullrhi -unattended

Environment: LITARENA_SCENE (the folder lit-scene wrote), LITARENA_CONFIG (matched | defaults),
LITARENA_DONE (a file written last, when everything is saved).

Makes, under /Game/Town: each mesh's three maps, one opaque material (M_Lit: base colour, normal,
occlusion-roughness-metalness) and an instance of it per mesh, the eight glTF meshes imported
through Interchange, the sky's cube map and its unlit material; and four maps, /Game/Maps/Town_L0
and Town_L128 (the camera path looping forever) and Stills_L0 and Stills_L128 (each shot held HOLD
frames), each with every instance as a StaticMeshActor, the sky sphere, the sun, the sky light, the
fog, the first N lamps and a post-process volume with the scene's fixed exposure.

Axes: Interchange turns glTF's (x, y, z) metres into Unreal's (x, z, y) centimetres
(GLTFCore ConversionUtilities.h ConvertVec3, the translator's unit multiplier 100): a mirror that
turns right-handed Y-up into left-handed Z-up. Everything placed here goes through the same `ue()`;
a turn of `yaw` about glTF +Y becomes a yaw of -yaw degrees about Unreal +Z.

Per config: `matched` keeps the maps uncompressed RGBA8 (as the other engines upload them), meshes
without Nanite, and the post-process volume switches off what the other engines do not do;
`defaults` takes Unreal's import defaults (block-compressed maps, Nanite meshes) and only fixes the
exposure.
"""

import json
import math
import os

import unreal

SCENE = os.environ["LITARENA_SCENE"]
CONFIG = os.environ["LITARENA_CONFIG"]
DONE = os.environ["LITARENA_DONE"]
assert CONFIG in ("matched", "defaults"), CONFIG
MATCHED = CONFIG == "matched"

# Stills: each shot held this many frames (the Godot and Rust entries hold 90 and save the 60th).
HOLD = 90

TOWN = "/Game/Town"
IMPORT = "/Game/Import"

tools = unreal.AssetToolsHelpers.get_asset_tools()
assets = unreal.EditorAssetLibrary
mel = unreal.MaterialEditingLibrary
actors = unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
levels = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)



def say(text):
    unreal.log("LitArena: " + text)


def ue(p):
    """glTF metres (x, y, z) to Unreal centimetres, as Interchange converts a glTF's vertices."""
    return unreal.Vector(p[0] * 100.0, p[2] * 100.0, p[1] * 100.0)


def look(direction):
    """The rotator whose forward axis (+X) points along `direction` (Unreal axes), roll 0."""
    x, y, z = direction.x, direction.y, direction.z
    return math.degrees(math.atan2(y, x)), math.degrees(math.atan2(z, math.hypot(x, y)))


def import_file(path, dest, factory=None):
    task = unreal.AssetImportTask()
    task.set_editor_property("filename", path)
    task.set_editor_property("destination_path", dest)
    task.set_editor_property("automated", True)
    task.set_editor_property("replace_existing", True)
    task.set_editor_property("save", False)
    if factory is not None:
        task.set_editor_property("factory", factory)
    tools.import_asset_tasks([task])
    paths = list(task.get_editor_property("imported_object_paths"))
    if not paths:
        raise RuntimeError(f"importing {path} made nothing")
    return [assets.load_asset(p) for p in paths]


def one_of(objects, cls, what):
    found = [o for o in objects if isinstance(o, cls)]
    if len(found) != 1:
        raise RuntimeError(f"{what}: expected one {cls.__name__}, got {[o.get_path_name() for o in objects]}")
    return found[0]


# Per map: (sRGB, compression, sampler type). `matched` keeps them uncompressed 8-bit RGBA as the
# other engines upload them (UserInterface2D and VectorDisplacementmap are Unreal's uncompressed
# BGRA8 settings, sRGB and linear); `defaults` takes Unreal's usual BC1/BC5/BC1.
TCS = unreal.TextureCompressionSettings
SAMPLER = unreal.MaterialSamplerType
MAP_SETTINGS = (
    {
        "base": (True, TCS.TC_EDITOR_ICON, SAMPLER.SAMPLERTYPE_COLOR),
        "normal": (False, TCS.TC_VECTOR_DISPLACEMENTMAP, SAMPLER.SAMPLERTYPE_LINEAR_COLOR),
        "orm": (False, TCS.TC_VECTOR_DISPLACEMENTMAP, SAMPLER.SAMPLERTYPE_LINEAR_COLOR),
    }
    if MATCHED
    else {
        "base": (True, TCS.TC_DEFAULT, SAMPLER.SAMPLERTYPE_COLOR),
        "normal": (False, TCS.TC_NORMALMAP, SAMPLER.SAMPLERTYPE_NORMAL),
        "orm": (False, TCS.TC_MASKS, SAMPLER.SAMPLERTYPE_MASKS),
    }
)


def import_maps(name):
    """A mesh's three maps: base colour (sRGB), normal (glTF's +Y up the image, so the green
    channel flipped for Unreal's convention, as Interchange's glTF translator does), and ORM
    (linear: occlusion R, roughness G, metalness B)."""
    out = {}
    for kind, (srgb, compression, _) in MAP_SETTINGS.items():
        tex = one_of(import_file(os.path.join(SCENE, "textures", f"{name}_{kind}.png"), f"{TOWN}/Textures"), unreal.Texture2D, f"{name}_{kind}")
        tex.set_editor_property("srgb", srgb)
        tex.set_editor_property("compression_settings", compression)
        tex.set_editor_property("flip_green_channel", kind == "normal")
        tex.set_editor_property("lod_group", unreal.TextureGroup.TEXTUREGROUP_WORLD)
        tex.set_editor_property("mip_gen_settings", unreal.TextureMipGenSettings.TMGS_FROM_TEXTURE_GROUP)
        assets.save_loaded_asset(tex)
        out[kind] = tex
    return out


def make_material(first_maps):
    path = f"{TOWN}/Materials/M_Lit"
    mat = tools.create_asset("M_Lit", f"{TOWN}/Materials", unreal.Material, unreal.MaterialFactoryNew())
    samplers = {}
    for i, (param, kind) in enumerate((("Base", "base"), ("Normal", "normal"), ("ORM", "orm"))):
        e = mel.create_material_expression(mat, unreal.MaterialExpressionTextureSampleParameter2D, -900, -300 + 300 * i)
        e.set_editor_property("parameter_name", param)
        e.set_editor_property("texture", first_maps[kind])
        e.set_editor_property("sampler_type", MAP_SETTINGS[kind][2])
        samplers[param] = e
    mel.connect_material_property(samplers["Base"], "RGB", unreal.MaterialProperty.MP_BASE_COLOR)
    if MATCHED:
        # An uncompressed normal map is sampled as plain colour: xy = 2 rg - 1, z rebuilt (as the
        # Normal sampler type's unpacking does for BC5).
        unpack = mel.create_material_expression(mat, unreal.MaterialExpressionConstantBiasScale, -600, 0)
        unpack.set_editor_property("bias", -0.5)
        unpack.set_editor_property("scale", 2.0)
        mask = mel.create_material_expression(mat, unreal.MaterialExpressionComponentMask, -450, 0)
        mask.set_editor_property("r", True)
        mask.set_editor_property("g", True)
        derive = mel.create_material_expression(mat, unreal.MaterialExpressionDeriveNormalZ, -300, 0)
        mel.connect_material_expressions(samplers["Normal"], "RGB", unpack, "")
        mel.connect_material_expressions(unpack, "", mask, "")
        mel.connect_material_expressions(mask, "", derive, "InXY")
        mel.connect_material_property(derive, "", unreal.MaterialProperty.MP_NORMAL)
    else:
        mel.connect_material_property(samplers["Normal"], "RGB", unreal.MaterialProperty.MP_NORMAL)
    mel.connect_material_property(samplers["ORM"], "R", unreal.MaterialProperty.MP_AMBIENT_OCCLUSION)
    mel.connect_material_property(samplers["ORM"], "G", unreal.MaterialProperty.MP_ROUGHNESS)
    mel.connect_material_property(samplers["ORM"], "B", unreal.MaterialProperty.MP_METALLIC)
    mat.set_editor_property("used_with_nanite", not MATCHED)
    mel.recompile_material(mat)
    assets.save_loaded_asset(mat)
    say(f"material {path}")
    return mat


def make_instance(mat, name, maps):
    mi = tools.create_asset(f"MI_{name}", f"{TOWN}/Materials", unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew())
    mel.set_material_instance_parent(mi, mat)
    mel.set_material_instance_texture_parameter_value(mi, "Base", maps["base"])
    mel.set_material_instance_texture_parameter_value(mi, "Normal", maps["normal"])
    mel.set_material_instance_texture_parameter_value(mi, "ORM", maps["orm"])
    assets.save_loaded_asset(mi)
    return mi


def import_mesh(name, mi):
    """The glTF through Interchange (its own materials and textures are dropped), moved to
    /Game/Town/Meshes, built with the file's normals and tangents, Nanite per config."""
    imported = import_file(os.path.join(SCENE, "meshes", f"{name}.gltf"), f"{IMPORT}/{name}")
    mesh = one_of(imported, unreal.StaticMesh, name)
    dest = f"{TOWN}/Meshes/SM_{name}"
    if not assets.rename_asset(mesh.get_path_name(), dest):
        raise RuntimeError(f"moving {mesh.get_path_name()} to {dest}")
    mesh = assets.load_asset(dest)
    # The StaticMeshEditorSubsystem is not there in a commandlet; its function library is.
    meshes_sub = unreal.EditorStaticMeshLibrary
    build = meshes_sub.get_lod_build_settings(mesh, 0)
    build.set_editor_property("recompute_normals", False)
    build.set_editor_property("recompute_tangents", False)
    build.set_editor_property("generate_lightmap_u_vs", False)
    meshes_sub.set_lod_build_settings(mesh, 0, build)
    nanite = mesh.get_editor_property("nanite_settings")
    nanite.set_editor_property("enabled", not MATCHED)
    mesh.set_editor_property("nanite_settings", nanite)
    mesh.set_material(0, mi)
    assets.save_loaded_asset(mesh)
    say(f"mesh {dest}: {mesh.get_num_vertices(0)} vertices, {mesh.get_num_triangles(0)} triangles, nanite {not MATCHED}")
    return mesh


def import_sky():
    """sky.hdr (64×32 equirectangular RGBE of the sky's radiance in nits) as a cube map, through
    the texture factory, which turns a long-lat HDR into a TextureCube."""
    cube = one_of(import_file(os.path.join(SCENE, "sky.hdr"), f"{TOWN}/Sky", unreal.TextureFactory()), unreal.TextureCube, "sky.hdr")
    assets.save_loaded_asset(cube)
    return cube


# The sky behind everything: a sphere SKY_RADIUS_CM round the town, two-sided, unlit, its emissive the
# sky's radiance in nits (Unreal's scene colour is in nits, as the other engines' background is).
# Unreal's height fog does not cover pixels where nothing was drawn, which would stay black.
SKY_RADIUS_CM = 500000.0


def make_sky_material(radiance):
    mat = tools.create_asset("M_Sky", f"{TOWN}/Sky", unreal.Material, unreal.MaterialFactoryNew())
    mat.set_editor_property("shading_model", unreal.MaterialShadingModel.MSM_UNLIT)
    mat.set_editor_property("two_sided", True)
    e = mel.create_material_expression(mat, unreal.MaterialExpressionConstant3Vector, -400, 0)
    e.set_editor_property("constant", color(radiance))
    mel.connect_material_property(e, "", unreal.MaterialProperty.MP_EMISSIVE_COLOR)
    mel.recompile_material(mat)
    assets.save_loaded_asset(mat)
    return mat


def spawn(cls, location=unreal.Vector(0, 0, 0), yaw=0.0, pitch=0.0):
    return actors.spawn_actor_from_class(cls, location, unreal.Rotator(roll=0.0, pitch=pitch, yaw=yaw))


def color(c):
    return unreal.LinearColor(c[0], c[1], c[2], 1.0)


def camera_views(scene, frames):
    """Per path frame: Unreal location and (pitch, yaw), yaw unwrapped so it never jumps by 360."""
    path = scene["camera"]["path"]
    out = []
    last_yaw = None
    for f in frames:
        p = path[f]
        eye, target = ue(p[0:3]), ue(p[3:6])
        yaw, pitch = look(target - eye)
        if last_yaw is not None:
            yaw += 360.0 * round((last_yaw - yaw) / 360.0)
        last_yaw = yaw
        out.append((eye, pitch, yaw))
    return out


def make_sequence(name, camera, keys, length):
    """A level sequence animating `camera`'s transform: `keys` are (display frame, view), constant
    interpolation (frame k shows the last key at or before k), 60 fps, evaluated frame-locked.
    Clock: one display frame per engine frame (PlayEveryFrame, with Sequencer.SecondsPerFrame=0 in
    the config), so rendered frame k shows sequence frame k whatever the frame took; the engine's
    fixed time step (-benchmark -fps=60, -UseFixedTimeStep) left the sequence on real time in the
    packaged 5.8 game."""
    seq = tools.create_asset(name, f"{TOWN}/Sequences", unreal.LevelSequence, unreal.LevelSequenceFactoryNew())
    seq.set_display_rate(unreal.FrameRate(60, 1))
    seq.set_evaluation_type(unreal.MovieSceneEvaluationType.FRAME_LOCKED)
    seq.set_clock_source(unreal.UpdateClockSource.PLAY_EVERY_FRAME)
    seq.set_playback_start(0)
    seq.set_playback_end(length)
    binding = seq.add_possessable(camera)
    track = binding.add_track(unreal.MovieScene3DTransformTrack)
    section = track.add_section()
    section.set_range(0, length)
    channels = section.get_all_channels()
    # Location X, Y, Z; rotation X (roll), Y (pitch), Z (yaw); scale X, Y, Z.
    constant = unreal.MovieSceneKeyInterpolation.CONSTANT
    for frame, (eye, pitch, yaw) in keys:
        t = unreal.FrameNumber(frame)
        for ch, v in zip(channels[0:6], (eye.x, eye.y, eye.z, 0.0, pitch, yaw)):
            ch.add_key(t, v, 0.0, unreal.MovieSceneTimeUnit.DISPLAY_RATE, constant)
    for ch in channels[6:9]:
        ch.set_default(1.0)
    assets.save_loaded_asset(seq)
    return seq


def build_map(path, scene, meshes, cube, sky_mat, lights, stills):
    if not levels.new_level(path, False):
        raise RuntimeError(f"new level {path}")
    world = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).get_editor_world()
    ws = world.get_world_settings()
    ws.set_editor_property("force_no_precomputed_lighting", True)

    for m, x, y, z, yaw, s in scene["instances"]:
        a = spawn(unreal.StaticMeshActor, ue((x, y, z)), yaw=-math.degrees(yaw))
        a.set_actor_scale3d(unreal.Vector(s, s, s))
        c = a.static_mesh_component
        c.set_static_mesh(meshes[m])
        c.set_collision_profile_name("NoCollision")
        c.set_mobility(unreal.ComponentMobility.STATIC)

    a = spawn(unreal.StaticMeshActor)
    k = SKY_RADIUS_CM / 50.0  # the engine sphere's radius is 50 cm
    a.set_actor_scale3d(unreal.Vector(k, k, k))
    c = a.static_mesh_component
    c.set_static_mesh(assets.load_asset("/Engine/BasicShapes/Sphere"))
    c.set_material(0, sky_mat)
    c.set_collision_profile_name("NoCollision")
    c.set_mobility(unreal.ComponentMobility.STATIC)
    c.set_cast_shadow(False)
    c.set_editor_property("affect_dynamic_indirect_lighting", False)
    c.set_editor_property("affect_distance_field_lighting", False)
    c.set_editor_property("visible_in_ray_tracing", False)

    sun = scene["sun"]
    d = sun["direction"]
    yaw, pitch = look(unreal.Vector(d[0], d[2], d[1]))
    a = spawn(unreal.DirectionalLight, unreal.Vector(0, 0, 1000), yaw=yaw, pitch=pitch)
    c = a.light_component
    c.set_mobility(unreal.ComponentMobility.MOVABLE)
    c.set_intensity(sun["lux"])
    c.set_light_color(color(sun["color"]), True)
    c.set_editor_property("use_temperature", False)
    c.set_cast_shadows(True)
    c.set_editor_property("dynamic_shadow_cascades", scene["shadows"]["cascades"])
    c.set_editor_property("dynamic_shadow_distance_movable_light", scene["shadows"]["distance_m"] * 100.0)
    c.set_editor_property("atmosphere_sun_light", False)

    a = spawn(unreal.SkyLight, unreal.Vector(0, 0, 1000))
    c = a.light_component
    c.set_mobility(unreal.ComponentMobility.MOVABLE)
    c.set_editor_property("source_type", unreal.SkyLightSourceType.SLS_SPECIFIED_CUBEMAP)
    c.set_cubemap(cube)
    c.set_intensity(1.0)
    c.set_editor_property("lower_hemisphere_is_black", False)
    c.set_real_time_capture(False)

    # Exponential fog the same at every height: the renderer's density is FogDensity / 1000 per cm
    # (SceneCore.cpp) and with no height falloff the shader's transmittance is
    # exp2(-Density * ln2 * distance) = exp(-Density * ln2^2 * distance) (HeightFogCommon.ush: the line
    # integral's limit ln2, then exp2), so FogDensity = per-metre extinction * 10 / ln2^2.
    sky = [c_ * scene["sky"]["nits"] for c_ in scene["sky"]["color"]]
    a = spawn(unreal.ExponentialHeightFog, unreal.Vector(0, 0, 0))
    c = a.get_editor_property("component")
    c.set_fog_density(scene["fog"]["density_per_m"] / 100.0 * 1000.0 / math.log(2.0) ** 2)
    c.set_fog_height_falloff(0.0)
    c.set_fog_inscattering_color(color(sky))
    c.set_directional_inscattering_color(unreal.LinearColor(0, 0, 0, 1))
    c.set_fog_max_opacity(1.0)
    c.set_start_distance(0.0)
    c.set_fog_cutoff_distance(0.0)
    c.set_volumetric_fog(False)
    c.set_second_fog_density(0.0)

    for l in scene["lights"][:lights]:
        a = spawn(unreal.PointLight, ue(l["position"]))
        c = a.light_component
        c.set_mobility(unreal.ComponentMobility.MOVABLE)
        c.set_editor_property("intensity_units", unreal.LightUnits.LUMENS)
        c.set_intensity(l["lumens"])
        c.set_light_color(color(l["color"]), True)
        c.set_attenuation_radius(l["radius"] * 100.0)
        c.set_editor_property("use_inverse_squared_falloff", True)
        c.set_cast_shadows(False)
        c.set_editor_property("source_radius", 0.0)
        c.set_editor_property("soft_source_radius", 0.0)

    # Fixed exposure: Unreal's manual exposure scales luminance by 2^(bias - camera EV100)
    # (PostProcessEyeAdaptation.cpp: white point 1 at EV100 0, LuminanceMax 1 with the default lens
    # attenuation 0.78); the scene's is 1 / (1.2 * 2^EV100), so bias = -(EV100 + log2 1.2) with the
    # physical camera off.
    ppv = spawn(unreal.PostProcessVolume)
    ppv.set_editor_property("unbound", True)
    pp = ppv.get_editor_property("settings")
    overrides = {
        "auto_exposure_method": unreal.AutoExposureMethod.AEM_MANUAL,
        "auto_exposure_apply_physical_camera_exposure": False,
        "auto_exposure_bias": -(scene["exposure_ev100"] + math.log2(1.2)),
    }
    if MATCHED:
        overrides.update(
            {
                "bloom_intensity": 0.0,
                "ambient_occlusion_intensity": 0.0,
                "motion_blur_amount": 0.0,
                "lens_flare_intensity": 0.0,
                "vignette_intensity": 0.0,
                "scene_fringe_intensity": 0.0,
                "film_grain_intensity": 0.0,
                "local_exposure_highlight_contrast_scale": 1.0,
                "local_exposure_shadow_contrast_scale": 1.0,
                "local_exposure_detail_strength": 1.0,
            }
        )
    for key, value in overrides.items():
        pp.set_editor_property("override_" + key, True)
        pp.set_editor_property(key, value)
    ppv.set_editor_property("settings", pp)

    # The camera: Unreal's field of view is horizontal (the default aspect constraint keeps it):
    # 2 atan(tan(fov_y / 2) * 16 / 9). The player's view through it from the first frame
    # (auto-activated for player 0); the sequence only moves it, so a loop's jump back to frame 0 is
    # no camera cut (a camera cut track would cut there and reset temporal history every loop).
    cam_desc = scene["camera"]
    hfov = math.degrees(2.0 * math.atan(math.tan(math.radians(cam_desc["fov_y_deg"]) / 2.0) * 16.0 / 9.0))
    first = camera_views(scene, [0])[0]
    cam = spawn(unreal.CameraActor, first[0], yaw=first[2], pitch=first[1])
    cc = cam.camera_component
    cc.set_field_of_view(hfov)
    cc.set_editor_property("aspect_ratio", 16.0 / 9.0)
    cc.set_editor_property("constrain_aspect_ratio", False)
    cam.set_editor_property("auto_activate_for_player", unreal.AutoReceiveInput.PLAYER0)
    spawn(unreal.PlayerStart, first[0] + unreal.Vector(0, 0, 100))

    name = path.rsplit("/", 1)[1]
    frames = cam_desc["frames"]
    if stills:
        shots = cam_desc["shots"]
        views = camera_views(scene, shots)
        seq = make_sequence(name, cam, [(i * HOLD, v) for i, v in enumerate(views)], len(shots) * HOLD)
    else:
        views = camera_views(scene, range(frames))
        seq = make_sequence(name, cam, list(enumerate(views)), frames)
    lsa = spawn(unreal.LevelSequenceActor)
    lsa.set_sequence(seq)
    ps = lsa.get_editor_property("playback_settings")
    ps.set_editor_property("auto_play", True)
    ps.set_editor_property("loop_count", unreal.MovieSceneSequenceLoopCount(value=-1))
    ps.set_editor_property("disable_movement_input", True)
    ps.set_editor_property("disable_look_at_input", True)
    ps.set_editor_property("hide_player", True)
    ps.set_editor_property("hide_hud", True)
    lsa.set_editor_property("playback_settings", ps)

    if not levels.save_current_level():
        raise RuntimeError(f"saving {path}")
    say(f"map {path}: {len(scene['instances'])} instances, {lights} lamps, horizontal fov {hfov:.4f}, sequence {seq.get_path_name()}")


def main():
    with open(os.path.join(SCENE, "scene.json"), encoding="utf-8") as f:
        scene = json.load(f)
    names = [m["name"] for m in scene["meshes"]]
    say(f"config {CONFIG}, scene {SCENE}: {names}")
    maps = {n: import_maps(n) for n in names}
    mat = make_material(maps[names[0]])
    meshes = [import_mesh(n, make_instance(mat, n, maps[n])) for n in names]
    assets.delete_directory(IMPORT)
    cube = import_sky()
    sky_mat = make_sky_material([c * scene["sky"]["nits"] for c in scene["sky"]["color"]])
    for lights in (0, len(scene["lights"])):
        build_map(f"/Game/Maps/Town_L{lights}", scene, meshes, cube, sky_mat, lights, stills=False)
        build_map(f"/Game/Maps/Stills_L{lights}", scene, meshes, cube, sky_mat, lights, stills=True)
    assets.save_directory("/Game", only_if_is_dirty=True, recursive=True)
    with open(DONE, "w", encoding="utf-8") as f:
        f.write(f"built {CONFIG}\n")
    say("done")


main()
