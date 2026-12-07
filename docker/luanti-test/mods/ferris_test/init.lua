-- Fixtures and commands for Ferris Luanti's integration tests. This mod is only for
-- the throwaway server in docker/luanti-test: its commands need no privilege.

-- Floor nodes with the groups that change how a player walks, which
-- minetest_game has none of (ice, its slippery node, it does have).
local function floor_node(name, description, tile, groups)
	groups.cracky = 3
	core.register_node("ferris_test:" .. name, {
		description = description,
		tiles = { tile },
		groups = groups,
	})
end

-- Something to walk into that hurts, and stays where it is put.
core.register_node("ferris_test:hurt", {
	description = "Hurts",
	tiles = { "default_lava.png" },
	walkable = false,
	damage_per_second = 4,
	groups = { cracky = 3 },
})

floor_node("bouncy", "Bouncy", "default_brick.png", { bouncy = 80 })
floor_node("no_jump", "No jumping", "default_obsidian.png", { disable_jump = 1 })
floor_node("no_descend", "No descending", "default_sandstone.png", { disable_descend = 1 })

-- The arena: its corner is in the floor's surface layer. The tests know these
-- positions, so change both together.
local ARENA = vector.new(-200, 8, -200)

local function fill(from, to, name, param2)
	for x = from[1], to[1] do
		for y = from[2], to[2] do
			for z = from[3], to[3] do
				core.set_node(ARENA:offset(x, y, z), { name = name, param2 = param2 })
			end
		end
	end
end

local function build_arena()
	-- bare ground and open air, with a margin round the fixtures
	fill({ -2, -4, -2 }, { 18, 0, 12 }, "default:stone")
	fill({ -2, 1, -2 }, { 18, 8, 12 }, "air")
	-- a pool three deep
	fill({ 0, -2, 0 }, { 4, 0, 4 }, "default:water_source")
	-- a column of stone with ladders up its west side
	fill({ 8, 1, 0 }, { 8, 5, 0 }, "default:stone")
	local on_the_east_wall = core.dir_to_wallmounted(vector.new(1, 0, 0))
	fill({ 7, 1, 0 }, { 7, 5, 0 }, "default:ladder_wood", on_the_east_wall)
	-- a ledge one node high, to walk into
	fill({ 12, 1, 11 }, { 12, 1, 11 }, "default:stone")
	-- a node that hurts whoever is in it
	fill({ 16, 1, 5 }, { 16, 1, 5 }, "ferris_test:hurt")
	-- patches of floor
	fill({ 10, 0, 0 }, { 14, 0, 4 }, "default:ice")
	fill({ 0, 0, 7 }, { 4, 0, 9 }, "ferris_test:bouncy")
	fill({ 6, 0, 7 }, { 8, 0, 9 }, "ferris_test:no_jump")
	fill({ 10, 0, 7 }, { 12, 0, 9 }, "ferris_test:no_descend")
end

-- Builds the arena afresh, undoing what a test did to it.
core.register_chatcommand("ft_arena", {
	description = "Build the Ferris Luanti test arena",
	func = function(name)
		core.emerge_area(ARENA:offset(-2, -4, -2), ARENA:offset(18, 8, 12),
			function(_, _, calls_remaining)
				if calls_remaining == 0 then
					build_arena()
					core.chat_send_player(name, "ferris_test: arena ready")
				end
			end)
		return true
	end,
})

-- Attachments: a seat is spawned where the player stands and the player is
-- attached to it.
core.register_entity("ferris_test:seat", {
	initial_properties = {
		visual = "cube",
		visual_size = { x = 0.5, y = 0.5 },
		textures = { "default_wood.png", "default_wood.png", "default_wood.png",
			"default_wood.png", "default_wood.png", "default_wood.png" },
		static_save = false,
	},
})

local seats = {} -- player name -> the seat's object

local function unseat(player)
	local seat = seats[player:get_player_name()]
	if seat then
		player:set_detach()
		seat:remove()
		seats[player:get_player_name()] = nil
	end
end

core.register_on_leaveplayer(unseat)

core.register_chatcommand("ft_attach", {
	description = "Attach yourself to a new seat",
	func = function(name)
		local player = core.get_player_by_name(name)
		unseat(player)
		seats[name] = core.add_entity(player:get_pos(), "ferris_test:seat")
		player:set_attach(seats[name], "", vector.zero(), vector.zero())
		return true, "ferris_test: attached"
	end,
})

core.register_chatcommand("ft_move_seat", {
	description = "Move your seat three nodes east",
	func = function(name)
		local seat = seats[name]
		if not seat then
			return false, "ferris_test: no seat"
		end
		seat:set_pos(seat:get_pos():offset(3, 0, 0))
		return true, "ferris_test: seat moved"
	end,
})

core.register_chatcommand("ft_detach", {
	description = "Leave your seat",
	func = function(name)
		unseat(core.get_player_by_name(name))
		return true, "ferris_test: detached"
	end,
})

-- Object commands: a model with a child attached, changed on request.
for _, name in ipairs({ "ferris_test:model", "ferris_test:model_child" }) do
	core.register_entity(name, {
		initial_properties = {
			visual = "cube",
			visual_size = { x = 0.3, y = 0.3 },
			textures = { "default_wood.png", "default_wood.png", "default_wood.png",
				"default_wood.png", "default_wood.png", "default_wood.png" },
			static_save = false,
		},
	})
end

local models = {} -- player name -> { model, child }

local function remove_model(name)
	for _, object in ipairs(models[name] or {}) do
		object:remove()
	end
	models[name] = nil
end

core.register_on_leaveplayer(function(player)
	remove_model(player:get_player_name())
end)

local model_steps = {
	dress = function(model)
		model:set_texture_mod("^[invert:rgb")
		model:set_sprite({ x = 1, y = 0 }, 3, 0.5, true)
		model:set_bone_override("Head", {
			position = { vec = { x = 1, y = 2, z = 3 }, absolute = true },
			rotation = { vec = { x = 0, y = math.pi / 2, z = 0 }, interpolation = 0.5 },
			scale = { vec = { x = 2, y = 2, z = 2 } },
		})
		model:set_animation({ x = 0, y = 10 }, 15)
		-- named tracks came in 5.17; older servers have only the one above
		if model.play_animation then
			model:play_animation("wave", { min_frame = 0, max_frame = 5, speed = 4, priority = 2 })
		end
	end,
	faster = function(model)
		if model.update_animation then
			model:update_animation("wave", { speed = 9 })
		else
			model:set_animation_frame_speed(9)
		end
	end,
	stop = function(model)
		if model.stop_animation then
			model:stop_animation("wave")
		end
	end,
}

core.register_chatcommand("ft_model", {
	params = "spawn | dress | faster | stop | remove",
	description = "Make a model with a child by you, and change it",
	func = function(name, param)
		if param == "spawn" then
			remove_model(name)
			local pos = core.get_player_by_name(name):get_pos():offset(1, 1, 0)
			local model = core.add_entity(pos, "ferris_test:model")
			local child = core.add_entity(pos, "ferris_test:model_child")
			child:set_attach(model, "", vector.zero(), vector.zero())
			models[name] = { model, child }
		elseif param == "remove" then
			remove_model(name)
		elseif model_steps[param] and models[name] then
			model_steps[param](models[name][1])
		else
			return false, "ferris_test: no such model step"
		end
		return true, "ferris_test: model " .. param
	end,
})

core.register_chatcommand("ft_hotbar", {
	params = "<slots>",
	description = "Set how many slots your hotbar has",
	func = function(name, param)
		if not core.get_player_by_name(name):hud_set_hotbar_itemcount(tonumber(param) or 0) then
			return false, "ferris_test: not a hotbar size"
		end
		return true, "ferris_test: hotbar set"
	end,
})

core.register_chatcommand("ft_kick", {
	params = "reconnect | stay",
	description = "Kick yourself, asking your client to reconnect or not",
	func = function(name, param)
		if param ~= "reconnect" and param ~= "stay" then
			return false, "ferris_test: reconnect or stay"
		end
		core.after(0, core.disconnect_player, name, "ferris_test kick", param == "reconnect")
		return true, "ferris_test: kicking"
	end,
})

-- A detached inventory of your own, ferris_test_<name>.
core.register_chatcommand("ft_inventory", {
	params = "<count> | remove",
	description = "Put that much dirt in your detached inventory, or remove it",
	func = function(name, param)
		local id = "ferris_test_" .. name
		if param == "remove" then
			core.remove_detached_inventory(id)
			return true, "ferris_test: inventory removed"
		end
		local inventory = core.get_inventory({ type = "detached", name = id })
		if not inventory then
			inventory = core.create_detached_inventory(id, {}, name)
			inventory:set_size("main", 2)
		end
		inventory:set_stack("main", 1, "default:dirt " .. (tonumber(param) or 1))
		return true, "ferris_test: inventory set"
	end,
})

core.register_chatcommand("ft_movement_privs", {
	params = "grant | revoke",
	description = "Give yourself fly, fast and noclip, or take them away",
	func = function(name, param)
		if param ~= "grant" and param ~= "revoke" then
			return false, "ferris_test: grant or revoke"
		end
		-- true grants a privilege, false revokes it
		local on = param == "grant"
		core.change_player_privs(name, { fly = on, fast = on, noclip = on })
		return true, "ferris_test: privileges set"
	end,
})

core.register_chatcommand("ft_physics", {
	params = "fast | reset",
	description = "Double your speed and allow the sneak glitch, or undo that",
	func = function(name, param)
		local fast = param == "fast"
		core.get_player_by_name(name):set_physics_override({
			speed = fast and 2 or 1,
			sneak_glitch = fast,
		})
		return true, "ferris_test: physics set"
	end,
})

core.register_chatcommand("ft_controls", {
	description = "Say which keys the server sees you hold, as get_player_control_bits",
	func = function(name)
		local player = core.get_player_by_name(name)
		if not player then
			return false, "ferris_test: no player"
		end
		return true, ("ferris_test: controls %d"):format(player:get_player_control_bits())
	end,
})

core.register_chatcommand("ft_hurt", {
	params = "<points>",
	description = "Take that many health points from yourself",
	func = function(name, param)
		local player = core.get_player_by_name(name)
		player:set_hp(math.max(0, player:get_hp() - (tonumber(param) or 1)))
		return true, "ferris_test: hurt"
	end,
})

-- A target that says it was punched or right-clicked and with what, and takes
-- no harm.
core.register_entity("ferris_test:target", {
	initial_properties = {
		visual = "cube",
		visual_size = { x = 0.8, y = 0.8 },
		textures = { "default_wood.png", "default_wood.png", "default_wood.png",
			"default_wood.png", "default_wood.png", "default_wood.png" },
		collisionbox = { -0.4, -0.4, -0.4, 0.4, 0.4, 0.4 },
		static_save = false,
	},
	on_punch = function(_, puncher)
		local name = puncher:get_player_name()
		core.chat_send_player(name, "ferris_test: punched with " ..
			puncher:get_wielded_item():get_name())
		return true
	end,
	on_rightclick = function(_, clicker)
		core.chat_send_player(clicker:get_player_name(), "ferris_test: right-clicked with " ..
			clicker:get_wielded_item():get_name())
	end,
})

core.register_chatcommand("ft_target", {
	description = "Put a target to punch or right-click two nodes east of you",
	func = function(name)
		local pos = core.get_player_by_name(name):get_pos():offset(2, 1, 0)
		core.add_entity(pos, "ferris_test:target")
		return true, "ferris_test: target ready"
	end,
})

-- A mob that punches any player close by, once a second, and goes away by
-- itself after half a minute.
core.register_entity("ferris_test:biter", {
	initial_properties = {
		visual = "cube",
		visual_size = { x = 0.6, y = 0.6 },
		textures = { "default_obsidian.png", "default_obsidian.png", "default_obsidian.png",
			"default_obsidian.png", "default_obsidian.png", "default_obsidian.png" },
		static_save = false,
	},
	timer = 0,
	age = 0,
	on_step = function(self, dtime)
		self.timer = self.timer + dtime
		self.age = self.age + dtime
		if self.age > 30 then
			self.object:remove()
			return
		end
		if self.timer < 1 then
			return
		end
		self.timer = 0
		local pos = self.object:get_pos()
		for _, player in ipairs(core.get_connected_players()) do
			if player:get_pos():distance(pos) <= 3 then
				player:punch(self.object, 1, {
					full_punch_interval = 1,
					damage_groups = { fleshy = 2 },
				})
			end
		end
	end,
})

core.register_chatcommand("ft_biter", {
	description = "Put a mob that bites two nodes east of you",
	func = function(name)
		local pos = core.get_player_by_name(name):get_pos():offset(2, 1, 0)
		core.add_entity(pos, "ferris_test:biter")
		return true, "ferris_test: biter ready"
	end,
})

-- What made the world, so the generated-world tests can tell whether the
-- places they know of are still there.
core.register_chatcommand("ft_world", {
	description = "Report the map generator and the map seed",
	func = function()
		return true, "ferris_test: world " .. core.get_mapgen_setting("mg_name")
			.. " " .. core.get_mapgen_setting("seed")
	end,
})

-- Where `pos` has room for a player: air for the feet and the head, on
-- something to stand on that is not `avoid`.
local function room_at(pos, avoid)
	local below = core.get_node(pos:offset(0, -1, 0)).name
	local def = core.registered_nodes[below]
	return core.get_node(pos).name == "air"
		and core.get_node(pos:offset(0, 1, 0)).name == "air"
		and def ~= nil and def.walkable and below ~= avoid
end

-- Finds the nearest node of a kind under the player, within `radius` (48
-- by default) and no lower than `lowest` (-192), with room to stand within
-- a few nodes of it, so a test can go there in the world as it was made
-- (lava in a cave, say).
core.register_chatcommand("ft_find_node", {
	params = "<node name> [<radius> [<lowest y>]]",
	description = "Find the nearest node of a kind below you, with room to stand beside it",
	func = function(name, param)
		local node, radius, lowest = param:match("^(%S+)%s*(%-?%d*)%s*(%-?%d*)$")
		radius = tonumber(radius) or 48
		lowest = tonumber(lowest) or -192
		local player = core.get_player_by_name(name)
		if not player or not node or not core.registered_nodes[node] then
			return false, "ferris_test: no such node or player"
		end
		local here = vector.round(player:get_pos())
		local minp = vector.new(here.x - radius, lowest, here.z - radius)
		local maxp = vector.new(here.x + radius, here.y, here.z + radius)
		core.emerge_area(minp, maxp, function(_, _, calls_remaining)
			if calls_remaining > 0 then
				return
			end
			-- in layers: the server refuses to search too big an area at once
			local found = {}
			for y = minp.y, maxp.y, 16 do
				local layer = core.find_nodes_in_area(vector.new(minp.x, y, minp.z),
					vector.new(maxp.x, math.min(y + 15, maxp.y), maxp.z), node)
				for _, pos in ipairs(layer) do
					found[#found + 1] = pos
				end
			end
			table.sort(found, function(a, b)
				return vector.distance(a, here) < vector.distance(b, here)
			end)
			for _, pos in ipairs(found) do
				for dy = -1, 2 do
					for dz = -3, 3 do
						for dx = -3, 3 do
							local stand = pos:offset(dx, dy, dz)
							if room_at(stand, node) then
								core.chat_send_player(name, ("ferris_test: found %d %d %d, stand at %d %d %d")
									:format(pos.x, pos.y, pos.z, stand.x, stand.y, stand.z))
								return
							end
						end
					end
				end
			end
			core.chat_send_player(name, ("ferris_test: none found (%d without room beside)"):format(#found))
		end)
		return true
	end,
})

-- Whether a node holds a player up and is not a liquid: rock, in a column.
local function solid(name)
	local def = core.registered_nodes[name]
	return def ~= nil and def.walkable and (def.liquidtype or "none") == "none"
end

-- Finds the node of a kind nearest the player, BURIED_RADIUS away at most and
-- between BURIED_LOWEST and BURIED_HIGHEST, with `depth` solid nodes (and two
-- more) straight above it, and reports it and the node `depth` above it. With
-- `carve`, it makes that node and the one over it air: a pocket for a player
-- to start digging down from. For the tests of what a player in rock knows
-- of what is below.
local BURIED_RADIUS = 160
local BURIED_LOWEST = -400
local BURIED_HIGHEST = -40
core.register_chatcommand("ft_buried", {
	params = "<node name> <depth> [carve]",
	description = "Find a node of a kind under solid rock, and say where",
	func = function(name, param)
		local node, depth, carve = param:match("^(%S+)%s+(%d+)%s*(%S*)$")
		depth = tonumber(depth)
		local player = core.get_player_by_name(name)
		if not player or not node or not core.registered_nodes[node] then
			return false, "ferris_test: no such node or player"
		end
		local here = vector.round(player:get_pos())
		local minp = vector.new(here.x - BURIED_RADIUS, BURIED_LOWEST, here.z - BURIED_RADIUS)
		local maxp = vector.new(here.x + BURIED_RADIUS, BURIED_HIGHEST, here.z + BURIED_RADIUS)
		core.emerge_area(minp, maxp:offset(0, depth + 3, 0), function(_, _, calls_remaining)
			if calls_remaining > 0 then
				return
			end
			-- in layers: the server refuses to search too big an area at once
			local found = {}
			for y = minp.y, maxp.y, 16 do
				local layer = core.find_nodes_in_area(vector.new(minp.x, y, minp.z),
					vector.new(maxp.x, math.min(y + 15, maxp.y), maxp.z), node)
				for _, pos in ipairs(layer) do
					found[#found + 1] = pos
				end
			end
			table.sort(found, function(a, b)
				return vector.distance(a, here) < vector.distance(b, here)
			end)
			for _, pos in ipairs(found) do
				local buried = true
				for up = 1, depth + 2 do
					if not solid(core.get_node(pos:offset(0, up, 0)).name) then
						buried = false
						break
					end
				end
				if buried then
					local top = pos:offset(0, depth, 0)
					if carve == "carve" then
						core.set_node(top, { name = "air" })
						core.set_node(top:offset(0, 1, 0), { name = "air" })
					end
					core.chat_send_player(name, ("ferris_test: buried %d %d %d, top %d %d %d")
						:format(pos.x, pos.y, pos.z, top.x, top.y, top.z))
					return
				end
			end
			core.chat_send_player(name, ("ferris_test: none buried (%d found)"):format(#found))
		end)
		return true
	end,
})

-- A small Logistica network for the tests, where the mod is loaded: each
-- call builds a new one, further along, placed as by the calling player
-- (who then owns it), and reports its corner. From the corner (x, y, z),
-- on the ground:
--   controller (x, y, z), cables from x+1 to x+6 along z,
--   and on the z+1 side of the cables:
--   x+1 access point; x+2 mass storage reserved for cobble, dirt and wood
--   and holding 50, 30 and 20; x+3 bulk requester filling a chest at z+2;
--   x+4 passive supplier chest with 10 apples; x+5 tool chest with a
--   steel pick; with `many`, x+6 another passive supplier chest, the two
--   holding one each of 60 more kinds of item from Minetest Game; with
--   `furnace`, a furnace in place of the chest the requester fills.
-- The player is to stand at (x+3, y, z+4).
if core.get_modpath("logistica") then
	local LOGISTICA_ORIGIN = vector.new(-150, 9, -150)
	local networks_built = 0

	core.register_chatcommand("ft_logistica", {
		params = "[many] [furnace] [pad]",
		description = "Build a new small Logistica network; with many, 60 more kinds of item in a second supplier; "
			.. "with furnace, a furnace for the requester to fill instead of a chest; "
			.. "with pad, a wireless access pad with 250 range for you",
		func = function(name, param)
			local player = core.get_player_by_name(name)
			if not player then
				return false, "ferris_test: no player"
			end
			local at = LOGISTICA_ORIGIN:offset(0, 0, -8 * networks_built)
			networks_built = networks_built + 1
			core.emerge_area(at:offset(-2, -2, -2), at:offset(9, 4, 6), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				-- placing as the player turns the node to face them, so a
				-- facing given is set afterwards
				local function place(dx, dz, node, param2)
					local pos = at:offset(dx, 0, dz)
					core.place_node(pos, { name = node }, player)
					if param2 then
						core.swap_node(pos, { name = node, param2 = param2 })
					end
				end
				-- the controller goes last, so the network forms around the
				-- machines: a mass storage added to a network already there never
				-- starts the timer that pulls its demand
				for dx = 1, 6 do
					place(dx, 0, "logistica:optic_cable")
				end
				place(1, 1, "logistica:access_point")
				place(2, 1, "logistica:mass_storage_basic")
				local options = {}
				for word in (param or ""):gmatch("%S+") do
					options[word] = true
				end
				place(3, 2, options.furnace and "default:furnace" or "default:chest")
				-- facing -z, so it fills what is behind it, at +z
				place(3, 1, "logistica:requester_stack", 0)
				place(4, 1, "logistica:passive_supplier")
				place(5, 1, "logistica:item_storage")
				-- off the network, which it needs no part of
				place(1, 3, "logistica:wireless_synchronizer")

				local storage = at:offset(2, 0, 1)
				local inv = core.get_meta(storage):get_inventory()
				for i, item in ipairs({ "default:cobble", "default:dirt", "default:wood" }) do
					inv:set_stack("filter", i, ItemStack(item))
				end
				for _, stack in ipairs({ "default:cobble 50", "default:dirt 30", "default:wood 20" }) do
					logistica.insert_item_into_mass_storage(storage, inv, ItemStack(stack))
				end
				local supplier = at:offset(4, 0, 1)
				core.get_meta(supplier):get_inventory():set_stack("main", 1, ItemStack("default:apple 10"))
				core.get_meta(at:offset(5, 0, 1)):get_inventory():set_stack("main", 1, ItemStack("default:pick_steel"))
				if options.many then
					place(6, 1, "logistica:passive_supplier")
					local held = {
						["default:cobble"] = true,
						["default:dirt"] = true,
						["default:wood"] = true,
						["default:apple"] = true,
						["default:pick_steel"] = true,
					}
					local others = {}
					for item, def in pairs(core.registered_items) do
						if item:find("^default:") and not held[item]
							and (def.groups.not_in_creative_inventory or 0) == 0 then
							others[#others + 1] = item
						end
					end
					table.sort(others)
					local suppliers = { supplier, at:offset(6, 0, 1) }
					for i = 1, 60 do
						local chest = suppliers[i <= 31 and 1 or 2]
						local slot = i <= 31 and i + 1 or i - 30
						core.get_meta(chest):get_inventory():set_stack("main", slot, ItemStack(others[i]))
					end
				end

				place(0, 0, "logistica:simple_controller")
				if options.pad then
					-- what one round in a Wireless Upgrader gives a new pad
					local pad = ItemStack("logistica:wireless_access_pad")
					local pad_meta = pad:get_meta()
					pad_meta:set_int(logistica.tools.wap.meta_range_key, 250)
					pad_meta:set_string("description", logistica.tools.wap.get_description_with_range(250))
					player:get_inventory():add_item("main", pad)
				end
				core.chat_send_player(name, ("ferris_test: logistica network at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})
end

-- A radiation source for the tests, where Technic is loaded: each call
-- places a uranium block (radioactive 4), further along, with lead blocks
-- 2 and 3 nodes from it along +x (as high as a player), and reports where
-- the uranium is.
if core.get_modpath("technic") then
	local RADIATION_ORIGIN = vector.new(-150, 9, 150)
	local sources_built = 0
	local TECHNIC_ORIGIN = vector.new(-150, 9, -150)
	local networks_built = 0

	-- A small LV network for the tests: each call builds a new one, further
	-- along, placed as by the calling player, and reports its corner. From
	-- the corner (x, y, z), on the ground: LV cable from x to x+10 along z;
	-- on top of it (y+1) a switching station at x, a generator burning coal
	-- at x+1, a battery box at x+2, a power monitor at x+3, and the
	-- machines: a grinder at x+4, an electric furnace at x+5, a compressor
	-- at x+6, an extractor at x+7 and an alloy furnace at x+8; beside it, at
	-- (x+4, y, z+1), a lamp, which takes 50 EU. With `nofuel` the generator
	-- has no coal; with `charged` the battery box starts with 20000 EU; with
	-- `mv` it is all MV, with no lamp, and a centrifuge at x+9 and a freezer
	-- at x+10. The player is to stand at (x+2, y, z+4), or by the machines
	-- at (x+6, y, z+3).
	local LV_MACHINES = { "grinder", "electric_furnace", "compressor", "extractor", "alloy_furnace" }
	local MV_MACHINES = { "grinder", "electric_furnace", "compressor", "extractor", "alloy_furnace",
		"centrifuge", "freezer" }

	core.register_chatcommand("ft_technic", {
		params = "[nofuel] [charged] [mv]",
		description = "Build a new small Technic LV (or MV) network",
		func = function(name, param)
			local player = core.get_player_by_name(name)
			if not player then
				return false, "ferris_test: no player"
			end
			local options = {}
			for word in (param or ""):gmatch("%S+") do
				options[word] = true
			end
			local at = TECHNIC_ORIGIN:offset(0, 0, -8 * networks_built)
			networks_built = networks_built + 1
			core.emerge_area(at:offset(-2, -2, -2), at:offset(12, 4, 6), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				local function place(dx, dy, dz, node)
					core.place_node(at:offset(dx, dy, dz), { name = node }, player)
				end
				local tier = options.mv and "mv" or "lv"
				for dx = 0, 10 do
					place(dx, 0, 0, "technic:" .. tier .. "_cable")
				end
				place(1, 1, 0, "technic:" .. tier .. "_generator")
				if not options.nofuel then
					core.get_meta(at:offset(1, 1, 0)):get_inventory():set_stack("src", 1, ItemStack("default:coal_lump 10"))
				end
				place(2, 1, 0, "technic:" .. tier .. "_battery_box0")
				if options.charged then
					core.get_meta(at:offset(2, 1, 0)):set_int("internal_EU_charge", 20000)
				end
				place(3, 1, 0, "technic:power_monitor")
				for i, machine in ipairs(options.mv and MV_MACHINES or LV_MACHINES) do
					place(3 + i, 1, 0, "technic:" .. tier .. "_" .. machine)
				end
				if not options.mv then
					place(4, 0, 1, "technic:lv_lamp")
				end
				-- the station last, so it finds the whole network
				place(0, 1, 0, "technic:switching_station")
				core.chat_send_player(name, ("ferris_test: technic network at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})

	core.register_chatcommand("ft_radiation", {
		description = "Place a uranium block with lead blocks on its +x side, and say where",
		func = function(name)
			local at = RADIATION_ORIGIN:offset(0, 0, 30 * sources_built)
			sources_built = sources_built + 1
			core.emerge_area(at:offset(-6, -1, -6), at:offset(6, 2, 6), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				core.set_node(at, { name = "technic:uranium_block" })
				for dx = 2, 3 do
					for dy = 0, 1 do
						core.set_node(at:offset(dx, dy, 0), { name = "technic:lead_block" })
					end
				end
				core.chat_send_player(name, ("ferris_test: uranium at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})

	-- Ground to prospect, for the tests: each call builds a new slab of
	-- stone in the air, further along, and reports the place (x, y, z) to
	-- stand. The slab is from x-6 to x+6, y-8 to y-1 and z-2 to z+2, with a
	-- gold block in it at (x, y-4, z), under the place, and one on it at
	-- (x+2, y, z) to point a prospector at. Nothing else is gold, so a
	-- prospector looking down from (x+5, y-1, z) finds none.
	local PROSPECT_ORIGIN = vector.new(-120, 40, 0)
	local slabs_built = 0

	core.register_chatcommand("ft_prospect", {
		description = "Build a slab of stone with a gold block in it, and say where to stand",
		func = function(name)
			local at = PROSPECT_ORIGIN:offset(0, 0, 20 * slabs_built)
			slabs_built = slabs_built + 1
			core.emerge_area(at:offset(-6, -8, -2), at:offset(6, 1, 2), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				for dx = -6, 6 do
					for dy = -8, -1 do
						for dz = -2, 2 do
							core.set_node(at:offset(dx, dy, dz), { name = "default:stone" })
						end
					end
				end
				core.set_node(at:offset(0, -4, 0), { name = "default:goldblock" })
				core.set_node(at:offset(2, 0, 0), { name = "default:goldblock" })
				core.chat_send_player(name, ("ferris_test: prospect at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})

	-- A row of technic chests for the tests: each call builds a new one,
	-- further along, placed as by the calling player, on a stone floor, and
	-- reports its corner (x, y, z). Along x from there: iron, copper,
	-- silver, gold and mithril chests, and a locked iron chest at x+5. The
	-- iron and copper chests hold 5 dirt, 30 sticks, 20 cobble and 3 dirt,
	-- in slots 1, 3, 5 and 7: unsorted. The player is to stand at
	-- (x+2, y, z+2).
	local CHESTS_ORIGIN = vector.new(-120, 9, -60)
	local rows_built = 0
	local CHESTS = { "iron", "copper", "silver", "gold", "mithril", "iron_locked" }
	local UNSORTED = { [1] = "default:dirt 5", [3] = "default:stick 30", [5] = "default:cobble 20",
		[7] = "default:dirt 3" }

	core.register_chatcommand("ft_chests", {
		description = "Build a row of technic chests, some holding unsorted items",
		func = function(name)
			local player = core.get_player_by_name(name)
			if not player then
				return false, "ferris_test: no player"
			end
			local at = CHESTS_ORIGIN:offset(0, 0, 8 * rows_built)
			rows_built = rows_built + 1
			core.emerge_area(at:offset(-2, -2, -2), at:offset(8, 3, 4), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				for dx = -1, 7 do
					for dz = -1, 3 do
						core.set_node(at:offset(dx, -1, dz), { name = "default:stone" })
						for dy = 0, 2 do
							core.remove_node(at:offset(dx, dy, dz))
						end
					end
				end
				for i, kind in ipairs(CHESTS) do
					local pos = at:offset(i - 1, 0, 0)
					core.place_node(pos, { name = "technic:" .. kind .. "_chest" }, player)
					if i <= 2 then
						local inv = core.get_meta(pos):get_inventory()
						for slot, stack in pairs(UNSORTED) do
							inv:set_stack("main", slot, ItemStack(stack))
						end
					end
				end
				core.chat_send_player(name, ("ferris_test: chests at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})
end

-- Fixtures for the tests, where techage is loaded.
if core.get_modpath("techage") then
	-- techage's hazards: each call builds a stone floor in the air, further
	-- along, and reports its corner (x, y, z). On it: the flames 1 to 7
	-- (which a coal burner makes) from (x+1, y, z) to (x+7, y, z), and an oil
	-- source at (x+2, y, z+2) walled in by stone so it does not flow. The
	-- player is to stand at (x+4, y, z+4).
	local HAZARDS_ORIGIN = vector.new(-90, 20, 0)
	local hazards_built = 0

	core.register_chatcommand("ft_ta_hazards", {
		description = "Place techage's flames and an oil source, and say where",
		func = function(name)
			local at = HAZARDS_ORIGIN:offset(0, 0, 10 * hazards_built)
			hazards_built = hazards_built + 1
			core.emerge_area(at:offset(-2, -2, -2), at:offset(9, 3, 6), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				for dx = -1, 8 do
					for dz = -1, 5 do
						core.set_node(at:offset(dx, -1, dz), { name = "default:stone" })
						for dy = 0, 2 do
							core.remove_node(at:offset(dx, dy, dz))
						end
					end
				end
				for n = 1, 7 do
					core.set_node(at:offset(n, 0, 0), { name = "techage:flame" .. n })
				end
				for _, wall in ipairs({ { 1, 2 }, { 3, 2 }, { 2, 1 }, { 2, 3 } }) do
					core.set_node(at:offset(wall[1], 0, wall[2]), { name = "default:stone" })
				end
				core.set_node(at:offset(2, 0, 2), { name = "techage:oil_source" })
				core.chat_send_player(name, ("ferris_test: techage hazards at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})

	-- A stone floor in the air, further along each call, cleared 6 nodes
	-- above, from (x-1, y-1, z-1) to (x+width, y-1, z+depth); calls `build(at)` once it
	-- is there and reports its corner (x, y, z) as `ferris_test: <what> at`.
	local floors_built = 0
	local FLOORS_ORIGIN = vector.new(-60, 20, 0)
	local function on_a_floor(name, what, width, depth, build)
		local at = FLOORS_ORIGIN:offset(0, 0, 16 * floors_built)
		floors_built = floors_built + 1
		core.emerge_area(at:offset(-2, -2, -2), at:offset(width + 1, 6, depth + 1), function(_, _, calls_remaining)
			if calls_remaining > 0 then
				return
			end
			for dx = -1, width do
				for dz = -1, depth do
					core.set_node(at:offset(dx, -1, dz), { name = "default:stone" })
					for dy = 0, 5 do
						core.remove_node(at:offset(dx, dy, dz))
					end
				end
			end
			build(at)
			core.chat_send_player(name, ("ferris_test: %s at %d %d %d"):format(what, at.x, at.y, at.z))
		end)
	end

	-- Machines with no power, placed as by the calling player: a TA2 grinder
	-- at (x, y, z) and a TA3 grinder at (x+2, y, z). The player is to stand at
	-- (x+1, y, z+3).
	core.register_chatcommand("ft_ta_machines", {
		description = "Place techage machines with no power, and say where",
		func = function(name)
			local player = core.get_player_by_name(name)
			if not player then
				return false, "ferris_test: no player"
			end
			on_a_floor(name, "techage machines", 6, 4, function(at)
				core.place_node(at, { name = "techage:ta2_grinder_pas" }, player)
				core.place_node(at:offset(2, 0, 0), { name = "techage:ta3_grinder_pas" }, player)
			end)
			return true
		end,
	})

	-- An empty floor 11 by 11 to build on, such as a charcoal pile with its
	-- lighter at (x+5, y+1, z+5).
	core.register_chatcommand("ft_ta_floor", {
		description = "Make an empty floor to build techage things on, and say where",
		func = function(name)
			on_a_floor(name, "techage floor", 11, 11, function() end)
			return true
		end,
	})

	-- Fast-forwards the charcoal pile whose lit lighter is at x y z: it is
	-- taken to have been lit 20 minutes earlier, and looked at within a
	-- second, so a whole pile turns to charcoal then.
	core.register_chatcommand("ft_ta_hurry", {
		params = "<x> <y> <z>",
		description = "Make a lit charcoal pile burn out now",
		func = function(_, param)
			local pos = core.string_to_pos("(" .. param:gsub(" ", ",") .. ")")
			if not pos or core.get_node(pos).name ~= "techage:lighter_burn" then
				return false, "ferris_test: no lit lighter there"
			end
			local meta = core.get_meta(pos)
			meta:set_int("ignite", meta:get_int("ignite") - 1200)
			core.get_node_timer(pos):start(1)
			return true, "ferris_test: hurried"
		end,
	})

	-- Gives the player <points> techage experience points, which TA5
	-- blocks (a teleport block's pairing, for one) ask for.
	core.register_chatcommand("ft_ta_expoints", {
		params = "<points>",
		description = "Set the player's techage experience points",
		func = function(name, param)
			local points = tonumber(param)
			local player = core.get_player_by_name(name)
			if not points or not player then
				return false, "ferris_test: no such points"
			end
			techage.set_expoints(player, points)
			return true, "ferris_test: experience points set"
		end,
	})

	-- Sets the time of day to <hour> (0 to 24), as solar modules (6 to 18)
	-- and wind turbines (5 to 9 and 17 to 21) need it.
	core.register_chatcommand("ft_ta_time", {
		params = "<hour>",
		description = "Set the time of day",
		func = function(_, param)
			local hour = tonumber(param)
			if not hour or hour < 0 or hour >= 24 then
				return false, "ferris_test: no such hour"
			end
			core.set_timeofday(hour / 24)
			return true, "ferris_test: time set"
		end,
	})

	-- A sea for a TA4 wind turbine, further along each time (turbines need
	-- 14 nodes between them): techage wants the mast's 41 by 41 surroundings
	-- to be water at y = 1 and mostly air from y = 2 to 22. In its middle is
	-- a stone platform 19 by 5 at y = 1 to stand on (from 6 nodes before the
	-- middle to 12 after it), and there is water at y = 0 everywhere, so that
	-- a TA4 water inlet works at its edge; says where its middle is.
	local OCEANS_ORIGIN = vector.new(400, 1, 0)
	local oceans_made = 0

	core.register_chatcommand("ft_ta_ocean", {
		description = "Make a sea for a wind turbine, and say where",
		func = function(name)
			local at = OCEANS_ORIGIN:offset(64 * oceans_made, 0, 0)
			oceans_made = oceans_made + 1
			local r = 21
			core.emerge_area(at:offset(-r, -1, -r), at:offset(r, 22, r), function(_, _, calls_remaining)
				if calls_remaining > 0 then
					return
				end
				local water, air, stone = {}, {}, {}
				for dx = -r, r do
					for dz = -r, r do
						local platform = dx >= -6 and dx <= 12 and math.abs(dz) <= 2
						table.insert(water, at:offset(dx, -1, dz))
						table.insert(platform and stone or water, at:offset(dx, 0, dz))
						for dy = 1, 21 do
							table.insert(air, at:offset(dx, dy, dz))
						end
					end
				end
				core.bulk_set_node(air, { name = "air" })
				core.bulk_set_node(water, { name = "default:water_source" })
				core.bulk_set_node(stone, { name = "default:stone" })
				core.chat_send_player(name, ("ferris_test: ocean at %d %d %d"):format(at.x, at.y, at.z))
			end)
			return true
		end,
	})
end
