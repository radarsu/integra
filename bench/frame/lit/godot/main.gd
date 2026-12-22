# The lit arena's Godot entry (Godot 4.7.2, Forward+ on Vulkan): the town loaded at run time from
# the scene's files (each mesh's glTF through GLTFDocument, its maps given mip chains here and
# sampled anisotropically), one MeshInstance3D an instance (as importing a town gives: culled one
# by one), the first N lamps as OmniLight3Ds without shadows, the sun as a DirectionalLight3D with
# 4 splits of 2048 texels (project.godot: a 4096 atlas) over 150 m, the sky's colour as background
# and ambient light, exponential fog, 4x MSAA (project.godot), AgX at the scene's EV100 through
# physical light units and a physical camera.
#
# Run: godot --path <this folder> -- --scene <dir> --lights N [--out report.json | --shots <dir>]
#      [--config name] [--warmup-loops 1] [--bg-scale s] [--ambient-scale s] [--shot-count n]
# The same plan as the Rust entries (src/bench.rs): rendered frame k shows path frame k mod F, one
# loop warms up, the next is measured; --shots holds each shot frame 90 frames and saves the 60th.
# Per measured frame: interval_ms (one _process to the next), gpu_ms (the viewport's GPU time,
# RenderingServer's timestamps), render_cpu_ms (the viewport's CPU render time: culling, sorting, encoding),
# setup_cpu_ms (the frame's setup), cpu_ms (those two summed: the renderer's CPU work on the frame), and
# process_ms (Performance's TIME_PROCESS, kept for reference only: it is not one frame's own).
extends Node3D

const HOLD := 90
const SHOT_AT := 60

var desc: Dictionary
var dir := ""
var lights := 0
var out := ""
var shots := ""
var config := "matched"
var warmup_loops := 1
var path_frames := 0
var k := -1
var started := false
var wait_frames := 0
var last_tick := 0
var camera: Camera3D
var viewport_rid: RID
var cols := {"interval_ms": [], "gpu_ms": [], "cpu_ms": [], "render_cpu_ms": [], "setup_cpu_ms": [], "process_ms": []}
var load_ms := 0.0
# Godot's colour background and colour ambient come out brighter than the same nits in the other
# engines (lit-arena.md, Calibration): scaled so the sky and the shade match integra's and Bevy's.
var bg_scale := 1.0 / PI
var ambient_scale := 1.0 / PI
var shot_count := -1


func _ready() -> void:
	var t0 := Time.get_ticks_msec()
	var a := OS.get_cmdline_user_args()
	var i := 0
	while i < a.size():
		match a[i]:
			"--scene": dir = a[i + 1]
			"--lights": lights = int(a[i + 1])
			"--out": out = a[i + 1]
			"--shots": shots = a[i + 1]
			"--config": config = a[i + 1]
			"--warmup-loops": warmup_loops = int(a[i + 1])
			"--bg-scale": bg_scale = float(a[i + 1])
			"--ambient-scale": ambient_scale = float(a[i + 1])
			"--shot-count": shot_count = int(a[i + 1])
			_: push_error("unknown option " + a[i]); get_tree().quit(2); return
		i += 2
	desc = JSON.parse_string(FileAccess.get_file_as_string(dir.path_join("scene.json")))
	path_frames = desc.camera.frames
	if shot_count > 0:
		desc.camera.shots = desc.camera.shots.slice(0, shot_count)
	lights = mini(lights, desc.lights.size())
	if shots != "":
		DirAccess.make_dir_recursive_absolute(shots)
	var meshes := []
	for m in desc.meshes:
		meshes.append(load_mesh(dir.path_join(m.gltf)))
	for inst in desc.instances:
		var node := MeshInstance3D.new()
		node.mesh = meshes[int(inst[0])]
		var s: float = inst[5]
		node.transform = Transform3D(Basis(Vector3.UP, inst[4]).scaled(Vector3(s, s, s)), Vector3(inst[1], inst[2], inst[3]))
		add_child(node)
	var sky := v3(desc.sky.color)
	var env := Environment.new()
	env.background_mode = Environment.BG_COLOR
	env.background_color = Color(sky.x, sky.y, sky.z)
	env.background_intensity = desc.sky.nits * bg_scale
	env.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	env.ambient_light_color = Color(sky.x, sky.y, sky.z)
	env.ambient_light_energy = ambient_scale
	env.tonemap_mode = Environment.TONE_MAPPER_AGX
	env.tonemap_exposure = 1.0
	env.fog_enabled = true
	env.fog_mode = Environment.FOG_MODE_EXPONENTIAL
	env.fog_density = desc.fog.density_per_m
	env.fog_light_color = Color(sky.x, sky.y, sky.z)
	env.fog_light_energy = bg_scale
	env.fog_sun_scatter = 0.0
	env.fog_aerial_perspective = 0.0
	env.fog_sky_affect = 1.0
	env.glow_enabled = false
	env.ssao_enabled = false
	env.ssil_enabled = false
	env.sdfgi_enabled = false
	env.ssr_enabled = false
	env.volumetric_fog_enabled = false
	var world := WorldEnvironment.new()
	world.environment = env
	add_child(world)
	var sun := DirectionalLight3D.new()
	var sd := v3(desc.sun.direction)
	sun.transform = Transform3D(Basis.looking_at(sd, Vector3.UP if absf(sd.y) < 0.99 else Vector3.FORWARD), Vector3.ZERO)
	var sc := v3(desc.sun.color)
	sun.light_color = Color(sc.x, sc.y, sc.z)
	sun.light_intensity_lux = desc.sun.lux
	sun.light_energy = 1.0
	sun.shadow_enabled = true
	sun.directional_shadow_mode = DirectionalLight3D.SHADOW_PARALLEL_4_SPLITS
	sun.directional_shadow_max_distance = desc.shadows.distance_m
	add_child(sun)
	for n in lights:
		var l = desc.lights[n]
		var o := OmniLight3D.new()
		o.position = v3(l.position)
		var c := v3(l.color)
		o.light_color = Color(c.x, c.y, c.z)
		o.light_intensity_lumens = l.lumens
		o.light_energy = 1.0
		o.omni_range = l.radius
		o.shadow_enabled = false
		add_child(o)
	camera = Camera3D.new()
	camera.fov = desc.camera.fov_y_deg
	camera.near = desc.camera.near
	camera.far = desc.camera.far
	var attributes := CameraAttributesPhysical.new()
	# EV100 = log2(N^2 / t * 100 / S): f/4 at 1/8 s and ISO 100 is EV100 7; set from the scene's.
	attributes.exposure_sensitivity = 100.0
	attributes.exposure_aperture = 4.0
	# Its shutter speed is 1 / t.
	attributes.exposure_shutter_speed = pow(2.0, desc.exposure_ev100) / 16.0
	# A physical camera sets the frustum itself: the focal length giving the scene's vertical
	# field of view on its 24 mm high frame.
	attributes.frustum_focal_length = 12.0 / tan(deg_to_rad(desc.camera.fov_y_deg) * 0.5)
	attributes.frustum_near = desc.camera.near
	attributes.frustum_far = desc.camera.far
	attributes.auto_exposure_enabled = false
	camera.attributes = attributes
	add_child(camera)
	camera.make_current()
	set_view(0)
	viewport_rid = get_viewport().get_viewport_rid()
	RenderingServer.viewport_set_measure_render_time(viewport_rid, true)
	load_ms = Time.get_ticks_msec() - t0
	print("godot: loaded in %d ms on %s (%s)" % [load_ms, RenderingServer.get_video_adapter_name(), RenderingServer.get_video_adapter_api_version()])


func v3(a) -> Vector3:
	return Vector3(a[0], a[1], a[2])


# A mesh's glTF, its maps given mip chains and anisotropic sampling.
func load_mesh(file: String) -> Mesh:
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(file, state)
	if err != OK:
		push_error("glTF %s: %s" % [file, error_string(err)])
		get_tree().quit(3)
	var root := doc.generate_scene(state)
	var mi: MeshInstance3D = root.find_children("*", "MeshInstance3D", true, false)[0] if not root is MeshInstance3D else root
	var mesh: Mesh = mi.mesh
	for s in mesh.get_surface_count():
		var mat := mesh.surface_get_material(s) as BaseMaterial3D
		mat.texture_filter = BaseMaterial3D.TEXTURE_FILTER_LINEAR_WITH_MIPMAPS_ANISOTROPIC
		mat.texture_repeat = true
		for slot in [BaseMaterial3D.TEXTURE_ALBEDO, BaseMaterial3D.TEXTURE_NORMAL, BaseMaterial3D.TEXTURE_ROUGHNESS, BaseMaterial3D.TEXTURE_METALLIC, BaseMaterial3D.TEXTURE_AMBIENT_OCCLUSION]:
			var tex := mat.get_texture(slot)
			if tex == null:
				continue
			var img: Image = tex.get_image()
			if not img.has_mipmaps():
				img.generate_mipmaps()
			mat.set_texture(slot, ImageTexture.create_from_image(img))
	root.queue_free()
	return mesh


func set_view(frame: int) -> void:
	var p = desc.camera.path[frame]
	camera.look_at_from_position(Vector3(p[0], p[1], p[2]), Vector3(p[3], p[4], p[5]), Vector3.UP)


func view_of(n: int) -> int:
	if shots != "":
		return desc.camera.shots[mini(n / HOLD, desc.camera.shots.size() - 1)]
	return n % path_frames


func _process(_delta: float) -> void:
	var now := Time.get_ticks_usec()
	if not started:
		# The path starts after 60 frames, once the first pipelines are built.
		wait_frames += 1
		started = wait_frames > 60
		last_tick = now
		return
	var warmup := warmup_loops * path_frames
	if k >= warmup and k < warmup + path_frames and shots == "":
		cols.interval_ms.append((now - last_tick) / 1000.0)
		var gpu := RenderingServer.viewport_get_measured_render_time_gpu(viewport_rid)
		var render_cpu := RenderingServer.viewport_get_measured_render_time_cpu(viewport_rid)
		var setup := RenderingServer.get_frame_setup_time_cpu()
		var process := Performance.get_monitor(Performance.TIME_PROCESS) * 1000.0
		cols.gpu_ms.append(gpu)
		cols.render_cpu_ms.append(render_cpu)
		cols.setup_cpu_ms.append(setup)
		cols.process_ms.append(process)
		cols.cpu_ms.append(render_cpu + setup)
	last_tick = now
	if shots != "" and k >= 0 and k % HOLD == SHOT_AT and k / HOLD < desc.camera.shots.size():
		await RenderingServer.frame_post_draw
		var img := get_viewport().get_texture().get_image()
		var name := "godot-%s-l%d-f%04d.png" % [config, lights, view_of(k)]
		img.save_png(shots.path_join(name))
		print("godot: still %s" % name)
	k += 1
	var done: bool = k >= desc.camera.shots.size() * HOLD if shots != "" else k >= warmup + path_frames
	if done:
		if shots == "":
			write_report()
		get_tree().quit()
		return
	set_view(view_of(k))


func write_report() -> void:
	var report := {
		"engine": "godot",
		"config": config,
		"lights": lights,
		"adapter": {"name": RenderingServer.get_video_adapter_name(), "vendor": RenderingServer.get_video_adapter_vendor(),
			"api": RenderingServer.get_video_adapter_api_version(), "driver": OS.get_video_adapter_driver_info()},
		"godot": Engine.get_version_info().string,
		"load_ms": load_ms,
		"path_frames": path_frames,
		"warmup_frames": warmup_loops * path_frames,
		"recorded": {"frames": cols.interval_ms.size(), "per_frame": cols},
	}
	var f := FileAccess.open(out, FileAccess.WRITE)
	f.store_string(JSON.stringify(report))
	f.close()
	print("godot: report %s" % out)
