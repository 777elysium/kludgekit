-- KludgeKit: Resident Evil Requiem (RE9) game state for keyboard lighting.
-- https://github.com/777elysium/kludgekit  (MIT licence)
--
-- Writes the player's state to reframework/data/kludgekit_re9.json whenever it changes (at most 25
-- times a second, and once a second anyway). KludgeKit reads that file; this script never reads
-- input, changes the game or loads anything else: plain Lua on REFramework's own API, so it runs
-- the same under Proton.
--
-- Install: put this file in the game folder's reframework/autorun/ (KludgeKit's Settings -> Game
-- data -> Resident Evil Requiem -> Install Lua script does it). REFramework on Proton needs the
-- Steam launch option  WINEDLLOVERRIDES="dinput8.dll=n,b" %command%
--
-- Where the numbers come from (names other Requiem tools use; the code is this script's own):
--   health      app.CharacterManager:getPlayerContextRef() (or get_PlayerContextFast)
--               -> get_HitPoint() -> get_CurrentHitPoint() / get_CurrentMaximumHitPoint();
--               get_IsDead()
--   ammo        the context's get_GameObject() -> component app.PlayerEquipment
--               -> getLoadedAmmoCount() / getLoadedAmmoCapacity()
--   pause       app.PauseManager's _CurrentPauseTypeBits (0 in play)
--   transitions app.SceneTransitionManager:get_IsRunningTransition()
--   cutscenes   app.GuiManager:get_CurrentSituationType() (tried: 0 or more means a cut scene or a
--               menu situation)
-- Not known for sure, so tried and reported in the menu and in kludgekit_re9_status.txt: who's
-- playing (Grace or Leon), from the context's character id or the player object's name. The
-- first time a player is found, the context's and HitPoint's field and method names go to
-- reframework/data/kludgekit_re9_fields.txt, so any guess can be put right.

local OUT_FILE = "kludgekit_re9.json"
local STATUS_FILE = "kludgekit_re9_status.txt"
local FIELDS_FILE = "kludgekit_re9_fields.txt"
local MIN_GAP = 0.04
local HEARTBEAT = 1.0

local state = { enabled = true, last_write = 0, last_json = nil, writes = 0, error = nil, found = {}, dumped = false }

local function call(obj, method, ...)
    if obj == nil then return nil end
    local ok, v = pcall(obj.call, obj, method, ...)
    if ok then return v end
    return nil
end

local function field(obj, name)
    if obj == nil then return nil end
    local ok, v = pcall(obj.get_field, obj, name)
    if ok then return v end
    return nil
end

local function singleton(name)
    local ok, s = pcall(sdk.get_managed_singleton, name)
    if ok then return s end
    return nil
end

local function first_of(label, obj, methods)
    for _, m in ipairs(methods) do
        local v = call(obj, m)
        if v ~= nil then
            state.found[label] = m
            return v
        end
    end
    state.found[label] = state.found[label] or false
    return nil
end

local function component(game_object, type_name)
    if game_object == nil then return nil end
    local ok, t = pcall(sdk.typeof, type_name)
    if not ok or t == nil then return nil end
    return call(game_object, "getComponent(System.Type)", t)
end

local function player_context()
    local m = singleton("app.CharacterManager")
    return call(m, "getPlayerContextRef") or call(m, "get_PlayerContextFast") or field(m, "_PlayerContextFast")
end

-- Who's playing: an id the context gives, or the player object's name.
local function who_is_playing(context)
    local id = first_of("character", context, { "get_CharacterID", "get_CharacterId", "get_CharacterKindID", "get_KindID" })
    local text = id ~= nil and tostring(id) or ""
    local go = call(context, "get_GameObject")
    local name = tostring(call(go, "get_Name") or "")
    local both = (text .. " " .. name):lower()
    if both:find("grace") then return "Grace", text, name end
    if both:find("leon") then return "Leon", text, name end
    return nil, text, name
end

-- Once: the names in the context and its HitPoint, with the numbers they hold now.
local function dump(context, hp)
    if state.dumped then return end
    state.dumped = true
    local lines = { "KludgeKit: Resident Evil Requiem, " .. os.date() }
    for _, who in ipairs({ { "player context", context }, { "HitPoint", hp } }) do
        local obj = who[2]
        local ok, td = pcall(function() return obj:get_type_definition() end)
        if ok and td then
            lines[#lines + 1] = "-- " .. who[1] .. " (" .. tostring(td:get_full_name()) .. ")"
            local okf, fs = pcall(td.get_fields, td)
            for _, f in ipairs(okf and fs or {}) do
                local okv, v = pcall(f.get_data, f, obj)
                local shown = okv and (type(v) == "number" or type(v) == "boolean") and (" = " .. tostring(v)) or ""
                lines[#lines + 1] = "field " .. f:get_name() .. shown
            end
            local okm, ms = pcall(td.get_methods, td)
            for _, m in ipairs(okm and ms or {}) do
                local n = m:get_name()
                if n:find("^get_") or n:find("^is") then lines[#lines + 1] = "method " .. n end
            end
        end
    end
    local f = io.open(FIELDS_FILE, "wb")
    if f then
        f:write(table.concat(lines, "\n") .. "\n")
        f:close()
    end
end

local function read_state()
    local out = { game = "re9" }
    local context = player_context()
    out.in_game = context ~= nil
    if context == nil then return out end

    local hp_obj = call(context, "get_HitPoint")
    local hp = tonumber(call(hp_obj, "get_CurrentHitPoint"))
    local max = tonumber(first_of("max_hp", hp_obj, { "get_CurrentMaximumHitPoint", "get_DefaultHitPoint", "get_MaxHitPoint" }))
    if hp and max and max > 0 then
        local dead = call(hp_obj, "get_IsDead") == true or call(context, "get_IsDead") == true
        if dead then hp = 0 end
        out.current_hp, out.max_hp = hp, max
        local r = hp / max
        out.health_state = (r <= 0.25 and "Danger") or (r <= 0.5 and "Caution") or "Fine"
    end

    local who, raw_id, raw_name = who_is_playing(context)
    out.character = who
    state.found.player_name = raw_name ~= "" and raw_name or false
    state.found.player_id = raw_id ~= "" and raw_id or false

    local equipment = component(call(context, "get_GameObject"), "app.PlayerEquipment")
    local loaded = tonumber(call(equipment, "getLoadedAmmoCount"))
    local capacity = tonumber(call(equipment, "getLoadedAmmoCapacity"))
    if loaded and capacity and capacity > 0 then
        out.weapon_ammo, out.weapon_max_ammo = loaded, capacity
        state.found.ammo = "app.PlayerEquipment"
    else
        state.found.ammo = false
    end

    local pause_bits = tonumber(field(singleton("app.PauseManager"), "_CurrentPauseTypeBits")) or 0
    local transition = call(singleton("app.SceneTransitionManager"), "get_IsRunningTransition") == true
    local situation = tonumber(call(singleton("app.GuiManager"), "get_CurrentSituationType"))
    out.in_cutscene_or_pause = pause_bits ~= 0 or transition or (situation ~= nil and situation >= 0)
    pcall(dump, context, hp_obj)
    return out
end

local function stable(t)
    local keys = {}
    for k in pairs(t) do keys[#keys + 1] = k end
    table.sort(keys)
    local parts = {}
    for _, k in ipairs(keys) do parts[#parts + 1] = k .. "=" .. tostring(t[k]) end
    return table.concat(parts, ";")
end

local last_status = nil
local function report()
    local parts = {}
    for k, v in pairs(state.found) do parts[#parts + 1] = k .. ": " .. tostring(v) end
    table.sort(parts)
    local line = table.concat(parts, " | ") .. " | error: " .. tostring(state.error)
    if line == last_status then return end
    last_status = line
    local f = io.open(STATUS_FILE, "wb")
    if f then
        f:write(os.date("%H:%M:%S ") .. line .. "\n")
        f:close()
    end
end

re.on_frame(function()
    if not state.enabled then return end
    local now = os.clock()
    if now - state.last_write < MIN_GAP then return end
    local ok, out = pcall(read_state)
    if not ok then
        state.error = tostring(out)
        report()
        return
    end
    state.error = nil
    local key = stable(out)
    if key == state.last_json and now - state.last_write < HEARTBEAT then return end
    out.at = os.time()
    if pcall(json.dump_file, OUT_FILE, out) then
        state.last_json, state.last_write, state.writes = key, now, state.writes + 1
    end
    report()
end)

re.on_draw_ui(function()
    if not imgui.tree_node("KludgeKit") then return end
    local changed
    changed, state.enabled = imgui.checkbox("Send the game state to KludgeKit", state.enabled)
    imgui.text("Updates written: " .. state.writes)
    for k, v in pairs(state.found) do
        imgui.text(k .. ": " .. (v and tostring(v) or "not found"))
    end
    if state.error then imgui.text("Problem: " .. state.error) end
    imgui.tree_pop()
end)
