-- KludgeKit: Resident Evil 4 (2023) game state for keyboard lighting.
-- https://github.com/777elysium/kludgekit  (MIT licence)
--
-- Writes the player's state to reframework/data/kludgekit_re4r.json whenever it changes (at most
-- 25 times a second). KludgeKit reads that file; this script never reads input, changes the game
-- or loads anything else: plain Lua on REFramework's own API, so it runs the same under Proton.
--
-- Install: put this file in "RESIDENT EVIL 4  BIOHAZARD RE4/reframework/autorun/" (KludgeKit's
-- Settings -> Game data -> Resident Evil 4 Remake -> Install Lua script does it). REFramework on
-- Proton needs the Steam launch option  WINEDLLOVERRIDES="dinput8.dll=n,b" %command%
--
-- Where the numbers come from (type and method names from REFramework mods: DualSense Companion,
-- RE4 Health Bars and the RE4R Archipelago client, all MIT; the code is this script's own):
--   health      chainsaw.CharacterManager:getPlayerContextRef():get_HitPoint()
--               -> get_CurrentHitPoint() / get_DefaultHitPoint()
--   weapon      the context's body (or head) object -> chainsaw.PlayerEquipment:get_EquipWeaponID()
--   ammo        chainsaw.PlayerManager:get_CurrentPlayer():get_InventoryController()
--               -> getEquippedWeapon():get_CurrentAmmoCount()
--   knife       chainsaw.Item:reduceDurability(System.Int32) (hooked: the item last worn down)
--               -> its _CurrentDurability; a knife use is counted only when that really drops
--               (the method is also called with nothing to take, and for other items)
--               -> _CurrentDurability / get__ItemDefine()._DefaultDurabilityMax
--   chapter     chainsaw.CampaignManager:get_CurrentChapter() (21100 = chapter 1 ... 25400 = 16)
--   cutscene    chainsaw.GuiManager:get_IsPlayingEvent()
--   pause       the 30_GameMaster object's chainsaw.gamemastering.MainFlowManager:get_IsInPause()
--   merchant    chainsaw.gui.shop.InGameShopGuiState_Enter / _Close (hooked)
--   character   chainsaw.InventoryManager's _ControllerTable: the key-item controller's context
--               index says who's playing (4000 Leon, 4100 Ashley, 4200 Ada)
-- Not yet known for sure, so tried and reported in the menu (and in kludgekit_re4r_status.txt):
-- the magazine size (else the most rounds seen in this weapon), reloading, the quick-select
-- slots and the typewriter. Anything not found is left out of the file, and KludgeKit leaves
-- those keys alone.

local OUT_FILE = "kludgekit_re4r.json"            -- relative to reframework/data
local STATUS_FILE = "kludgekit_re4r_status.txt"
local MIN_GAP = 0.04                               -- s between writes (25 Hz)
local HEARTBEAT = 1.0                              -- s: rewrite even when nothing changed

local state = {
    enabled = true, last_write = 0, last_json = nil, writes = 0, error = nil,
    knife = nil, knife_addr = nil, knife_last = nil, knife_uses = 0, in_shop = false, in_typewriter = false,
    max_seen = {}, found = {},
}

-- Chapters 1-6 are the village, 7-11 the castle, 12-16 the island.
local CHAPTER = {
    [21100] = 1, [21200] = 2, [21300] = 3, [22100] = 4, [22200] = 5, [22300] = 6,
    [23100] = 7, [23200] = 8, [23300] = 9, [24100] = 10, [24200] = 11, [24300] = 12,
    [25100] = 13, [25200] = 14, [25300] = 15, [25400] = 16,
}
local function zone_of(chapter)
    if not chapter then return nil end
    if chapter <= 6 then return "Village" end
    if chapter <= 11 then return "Castle" end
    return "Island"
end

-- -- small helpers ------------------------------------------------------------------------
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

-- The first of `methods` that answers on obj (remembered per label, shown in the menu).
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

local function singleton(name)
    local ok, s = pcall(sdk.get_managed_singleton, name)
    if ok then return s end
    return nil
end

local function component(game_object, type_name)
    if game_object == nil then return nil end
    local ok, t = pcall(sdk.typeof, type_name)
    if not ok or t == nil then return nil end
    return call(game_object, "getComponent(System.Type)", t)
end

-- -- hooks: the knife and the merchant ----------------------------------------------------
-- method_name: one name, or a list of names to try in turn.
local function hook(type_name, method_name, pre)
    local td = sdk.find_type_definition(type_name)
    local m = nil
    for _, name in ipairs(type(method_name) == "table" and method_name or { method_name }) do
        m = td and td:get_method(name)
        if m ~= nil then
            method_name = name
            break
        end
    end
    if m == nil then
        state.found["hook " .. type_name] = false
        return
    end
    sdk.hook(m, function(args)
        pcall(pre, args)
        return sdk.PreHookResult.CALL_ORIGINAL
    end, function(retval) return retval end)
    state.found["hook " .. type_name] = method_name
end

-- Every knife slash, parry or stealth kill wears the knife: the item that loses durability is
-- the one to watch. Calls that take nothing are ignored here, and uses are counted where the
-- durability is read (only a real drop counts).
hook("chainsaw.Item", "reduceDurability(System.Int32)", function(args)
    local amount = sdk.to_int64(args[3]) & 0xFFFFFFFF
    if amount <= 0 or amount >= 0x80000000 then return end
    local item = sdk.to_managed_object(args[2])
    if item == nil then return end
    -- the same knife comes back as a new wrapper each call: compare where it lives
    local ok, addr = pcall(item.get_address, item)
    if not ok then addr = nil end
    if addr == nil or addr ~= state.knife_addr then
        state.knife, state.knife_addr, state.knife_last = item, addr, nil
    end
end)

for _, t in ipairs({ "chainsaw.gui.shop.InGameShopGuiState_Enter", "chainsaw.gui.shop.InGameShopGuiState_PurchaseEnter" }) do
    if sdk.find_type_definition(t) then
        hook(t, { "enter", "onEnter" }, function() state.in_shop = true end)
        break
    end
end
hook("chainsaw.gui.shop.InGameShopGuiState_Close", { "enter", "onEnter" }, function() state.in_shop = false end)

-- The typewriter's menu (names tried; the menu shows whether one was found).
for _, t in ipairs({ "chainsaw.gui.typewriter.TypewriterGuiState_Enter", "chainsaw.gui.save.SaveGuiState_Enter" }) do
    if sdk.find_type_definition(t) then
        hook(t, { "enter", "onEnter" }, function() state.in_typewriter = true end)
        break
    end
end
for _, t in ipairs({ "chainsaw.gui.typewriter.TypewriterGuiState_Close", "chainsaw.gui.save.SaveGuiState_Close" }) do
    if sdk.find_type_definition(t) then
        hook(t, { "enter", "onEnter" }, function() state.in_typewriter = false end)
        break
    end
end

-- -- reading the game ---------------------------------------------------------------------
local function player_context()
    return call(singleton("chainsaw.CharacterManager"), "getPlayerContextRef")
end

-- The 30_GameMaster object's MainFlowManager (for pause).
local flow_cache = nil
local function main_flow_manager()
    if flow_cache ~= nil then return flow_cache end
    local ok, scene = pcall(function()
        local sm = sdk.get_native_singleton("via.SceneManager")
        return sdk.call_native_func(sm, sdk.find_type_definition("via.SceneManager"), "get_CurrentScene")
    end)
    if not ok or scene == nil then return nil end
    local master = call(scene, "findGameObject(System.String)", "30_GameMaster")
    local t = sdk.game_namespace("gamemastering.MainFlowManager")
    flow_cache = component(master, t)
    return flow_cache
end

local function equipment(context)
    for _, getter in ipairs({ "get_BodyGameObject", "get_HeadGameObject" }) do
        local e = component(call(context, getter), "chainsaw.PlayerEquipment")
        if e then return e end
    end
    return nil
end

local function inventory_controller()
    local player = call(singleton("chainsaw.PlayerManager"), "get_CurrentPlayer")
    local c = call(player, "get_InventoryController")
    if c then return c end
    player = call(singleton("chainsaw.CharacterManager"), "get_ManualPlayer")
    return call(player, "get_InventoryController")
end

-- Knives and grenades have no magazine (DualSense Companion's weapon ID families).
local function is_gun(id)
    if not id or id < 0 then return false end
    local family = math.floor(id / 100)
    return family >= 40 and family <= 49 or (id >= 6000 and id < 6107) or id == 6111 or id == 6112 or
        id == 6113 or id == 6114 or id == 6300 or id == 6304
end

local function has_method(obj, name)
    local ok, td = pcall(obj.get_type_definition, obj)
    return ok and td ~= nil and td:get_method(name) ~= nil
end

local function quick_slots(controller)
    -- Tried in turn; each should give the item in quick-select slot i (0-7), nil when empty.
    -- (A :call to a method the type doesn't have returns nil rather than failing, so the
    -- method is looked up first.)
    for _, m in ipairs({ "getShortcutItem(System.Int32)", "getShortCutItem(System.Int32)",
                         "getQuickSlotItem(System.Int32)" }) do
        if has_method(controller, m) then
            state.found.quick_slots = m
            local slots = {}
            for i = 0, 7 do
                local ok2, item = pcall(controller.call, controller, m, i)
                slots[i + 1] = ok2 and item ~= nil
            end
            return slots
        end
    end
    state.found.quick_slots = false
    return nil
end

-- Who's playing, from whose key-item inventory is live (checked once a second).
local WHO = { [4000] = "Leon", [4100] = "Ashley", [4200] = "Ada" }
local who_cache = { at = -10, name = nil }
local function who_is_playing()
    local now = os.clock()
    if now - who_cache.at < 1.0 then return who_cache.name end
    who_cache.at = now
    local table_ = field(singleton("chainsaw.InventoryManager"), "_ControllerTable")
    local entries = field(table_, "_entries") or field(table_, "entries")
    local ok, items = pcall(function() return entries:get_elements() end)
    if not ok or type(items) ~= "table" then return who_cache.name end
    for _, entry in ipairs(items) do
        local key = field(entry, "key") or field(entry, "_key")
        local value = field(entry, "value") or field(entry, "_value")
        local okt, name = pcall(function() return value:get_type_definition():get_full_name() end)
        if key and okt and name == "chainsaw.KeyItemInventoryController" then
            local index = tonumber(field(key, "_Index"))
            who_cache.name = WHO[index] or (index and tostring(index)) or who_cache.name
            state.found.character = "_ControllerTable"
            return who_cache.name
        end
    end
    return who_cache.name
end

local function read_state()
    local out = {}
    local context = player_context()
    out.in_game = context ~= nil
    out.character = who_is_playing()

    local hp_obj = call(context, "get_HitPoint")
    local hp = tonumber(call(hp_obj, "get_CurrentHitPoint"))
    local max = tonumber(call(hp_obj, "get_DefaultHitPoint"))
    if hp and max and max > 0 then
        out.current_hp, out.max_hp = hp, max
        local r = hp / max
        out.health_state = (r <= 0.25 and "Danger") or (r <= 0.5 and "Caution") or "Fine"
    end

    local weapon = tonumber(call(equipment(context), "get_EquipWeaponID()"))
    out.weapon_id = weapon
    local controller = inventory_controller()
    if is_gun(weapon) and controller then
        local item = call(controller, "getEquippedWeapon")
        local ammo = tonumber(call(item, "get_CurrentAmmoCount"))
        if ammo then
            out.weapon_ammo = ammo
            local cap = tonumber(first_of("magazine", item, { "get_AmmoCapacity", "get_MaxAmmoCount", "getMaxAmmoCount",
                                                              "get_CurrentAmmoCapacity" }))
            local seen = math.max(state.max_seen[weapon] or 0, ammo)
            state.max_seen[weapon] = seen
            out.weapon_max_ammo = cap or seen
        end
        local reloading = first_of("reloading", equipment(context), { "get_IsReloading", "get_IsReload", "isReloading" })
        out.is_reloading = reloading == true
    elseif weapon then
        out.is_melee = true
    end
    if controller then out.quick_slots = quick_slots(controller) end

    if state.knife then
        local cur = tonumber(field(state.knife, "_CurrentDurability"))
        if cur and state.knife_last and cur < state.knife_last then
            state.knife_uses = state.knife_uses + 1
        end
        if cur then state.knife_last = cur end
        local def = call(state.knife, "get__ItemDefine")
        local top = tonumber(field(def, "_DefaultDurabilityMax"))
        if cur and top and top > 0 then
            out.knife_durability_pct = math.max(0, math.min(100, math.floor(cur * 100 / top + 0.5)))
        end
    end
    out.knife_uses = state.knife_uses

    local chapter = CHAPTER[tonumber(call(singleton("chainsaw.CampaignManager"), "get_CurrentChapter")) or -1]
    out.chapter = chapter
    out.chapter_zone = zone_of(chapter)

    local event = call(singleton("chainsaw.GuiManager"), "get_IsPlayingEvent") == true
    local paused = call(main_flow_manager(), "get_IsInPause") == true
    out.in_cutscene_or_pause = event or paused
    out.in_merchant_or_typewriter = state.in_shop or state.in_typewriter
    return out
end

-- A stable text form, to tell whether anything changed.
local function stable(t)
    local keys = {}
    for k in pairs(t) do keys[#keys + 1] = k end
    table.sort(keys)
    local parts = {}
    for _, k in ipairs(keys) do
        local v = t[k]
        if type(v) == "table" then
            local inner = {}
            for i, x in ipairs(v) do inner[i] = tostring(x) end
            v = "[" .. table.concat(inner, ",") .. "]"
        end
        parts[#parts + 1] = k .. "=" .. tostring(v)
    end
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
