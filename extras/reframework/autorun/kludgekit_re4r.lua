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
--   Mercenaries the scene's chainsaw.MercenariesModeController: get_StageKind() (0 Village,
--               1 Castle, 2 Island, 3 Docks) and _PlayerCharacterKind (0 Leon, 1 Luis, 2 Krauser,
--               3 HUNK, 4 Ada, 5 Wesker), as the RE4R Archipelago client reads them.
--               The time left, the combo, the kills and Mayhem Mode (its gauge, whether it's on and
--               the stocked gauges) are tried by likely names; the first time
--               the mode runs, the controller's own field and method names (with the numbers in
--               them) go to reframework/data/kludgekit_re4r_mercenaries.txt, so the right ones
--               can be filled in.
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

-- -- The Mercenaries --------------------------------------------------------------------
local function current_scene()
    local ok, scene = pcall(function()
        local sm = sdk.get_native_singleton("via.SceneManager")
        return sdk.call_native_func(sm, sdk.find_type_definition("via.SceneManager"), "get_CurrentScene")
    end)
    if ok then return scene end
    return nil
end

local merc = { at = -10, controller = nil, dumped = false }
local function merc_controller()
    local now = os.clock()
    if now - merc.at < 0.5 then return merc.controller end
    state.found.mercenaries = false
    merc.at = now
    merc.controller = nil
    local scene = current_scene()
    local okt, t = pcall(sdk.typeof, "chainsaw.MercenariesModeController")
    if scene == nil or not okt or t == nil then return nil end
    -- (as the RE4R Archipelago client searches: by elements, else by count and index)
    for _, how in ipairs({ "findComponents(System.Type)", "findComponents" }) do
        local found = call(scene, how, t)
        local first = nil
        local ok, items = pcall(function() return found:get_elements() end)
        if ok and type(items) == "table" and items[1] ~= nil then
            first = items[1]
        elseif found ~= nil then
            local n = tonumber(call(found, "get_Count")) or tonumber(call(found, "get_size")) or tonumber(call(found, "get_Length"))
            if n and n > 0 then
                first = call(found, "get_Item", 0) or call(found, "Get", 0)
                if first == nil then
                    local oke, e = pcall(function() return found:get_element(0) end)
                    if oke then first = e end
                end
            end
        end
        if first ~= nil then
            merc.controller = first
            state.found.mercenaries = "MercenariesModeController (" .. how .. ")"
            return first
        end
    end
    state.found.mercenaries = sdk.find_type_definition("chainsaw.MercenariesModeController") and "none in the scene" or "no such type"
    return nil
end

local MERC_STAGES = { [0] = "Village", [1] = "Castle", [2] = "Island", [3] = "Docks" }
local MERC_PEOPLE = { [0] = "Leon", [1] = "Luis", [2] = "Krauser", [3] = "HUNK", [4] = "Ada", [5] = "Wesker" }

local function number_of(obj, names)
    for _, n in ipairs(names) do
        local v
        if n:sub(1, 1) == "_" then v = field(obj, n) else v = call(obj, n) end
        if type(v) == "number" then return v, n end
        -- a timer or counter kept in its own small object (SimpleAntiMemoryCheat… and the like)
        if v ~= nil and type(v) == "userdata" then
            local inner = call(v, "get_Value") or call(v, "get_Value()") or field(v, "_Value")
            if type(inner) == "number" then return inner, n end
        end
    end
    return nil, nil
end

-- Once: the controller's fields and methods, with the numbers they hold now.
local function dump_merc(controller)
    if merc.dumped then return end
    merc.dumped = true
    local ok, td = pcall(controller.get_type_definition, controller)
    if not ok or td == nil then return end
    local lines = { "KludgeKit: chainsaw.MercenariesModeController, " .. os.date() }
    local okf, fields = pcall(td.get_fields, td)
    if okf and type(fields) == "table" then
        for _, f in ipairs(fields) do
            local name = f:get_name()
            local okv, v = pcall(f.get_data, f, controller)
            local shown = okv and (type(v) == "number" or type(v) == "boolean") and tostring(v) or ""
            local okn, tn = pcall(function() return f:get_type():get_full_name() end)
            lines[#lines + 1] = "field " .. name .. " : " .. (okn and tn or "?") .. (shown ~= "" and (" = " .. shown) or "")
        end
    end
    local okm, methods = pcall(td.get_methods, td)
    if okm and type(methods) == "table" then
        for _, m in ipairs(methods) do
            local name = m:get_name()
            if name:find("^get_") or name:find("^is") or name:find("Time") or name:find("Combo") or name:find("Kill")
                or name:find("Score") or name:find("Mayhem") then
                lines[#lines + 1] = "method " .. name
            end
        end
    end
    -- Mayhem Mode may be kept elsewhere: the manager's and the player context's names that say so
    for _, who in ipairs({ { "chainsaw.MercenariesManager", singleton("chainsaw.MercenariesManager") },
                           { "player context", player_context() } }) do
        local obj = who[2]
        local okd, d = pcall(function() return obj:get_type_definition() end)
        if okd and d then
            lines[#lines + 1] = "-- " .. who[1] .. " (" .. tostring(d:get_full_name()) .. ")"
            local okf2, fs = pcall(d.get_fields, d)
            for _, f in ipairs(okf2 and fs or {}) do
                local name = f:get_name()
                if who[1] == "chainsaw.MercenariesManager" or name:find("Mayhem") then
                    local okv, v = pcall(f.get_data, f, obj)
                    local shown = okv and (type(v) == "number" or type(v) == "boolean") and (" = " .. tostring(v)) or ""
                    lines[#lines + 1] = "field " .. name .. shown
                end
            end
            local okm2, ms = pcall(d.get_methods, d)
            for _, m in ipairs(okm2 and ms or {}) do
                if m:get_name():find("Mayhem") then lines[#lines + 1] = "method " .. m:get_name() end
            end
        end
    end
    local f = io.open("kludgekit_re4r_mercenaries.txt", "wb")
    if f then
        f:write(table.concat(lines, "\n") .. "\n")
        f:close()
    end
end

local function read_mercenaries(out)
    local c = merc_controller()
    if c == nil then return end
    out.mode = "Mercenaries"
    local stage = tonumber(call(c, "get_StageKind")) or tonumber(field(c, "_StageKind"))
    out.chapter_zone = MERC_STAGES[stage] or out.chapter_zone
    local who = tonumber(field(c, "_PlayerCharacterKind"))
    out.character = MERC_PEOPLE[who] or out.character
    out.chapter = nil
    local time, tname = number_of(c, { "get_RemainingTime", "get_RemainTime", "get_LeftTime", "get_TimeLimit",
        "get_Timer", "_RemainingTime", "_RemainTime", "_LeftTime", "_Timer", "_Time" })
    if time then
        out.merc_time_left = math.floor(time * 10 + 0.5) / 10
        state.found.merc_time = tname
    else
        state.found.merc_time = false
    end
    local combo, cname = number_of(c, { "get_Combo", "get_ComboCount", "get_CurrentCombo", "_Combo", "_ComboCount",
        "_CurrentCombo" })
    if combo then
        out.merc_combo = math.floor(combo)
        state.found.merc_combo = cname
    else
        state.found.merc_combo = false
    end
    -- Mayhem Mode: the gauge (as a share of a full one), whether it's on, and full gauges stocked
    local gauge, gname = number_of(c, { "get_MayhemGauge", "get_MayhemGaugeRate", "get_MayhemPoint", "get_MayhemValue",
        "_MayhemGauge", "_MayhemGaugeRate", "_MayhemPoint", "_MayhemValue", "_MayhemModeGauge" })
    if gauge then
        local top = number_of(c, { "get_MayhemGaugeMax", "get_MayhemPointMax", "_MayhemGaugeMax", "_MayhemPointMax",
            "_MayhemMax" })
        if top and top > 0 then gauge = gauge / top elseif gauge > 1 then gauge = gauge / 100 end
        out.merc_mayhem = math.max(0, math.min(1, math.floor(gauge * 100 + 0.5) / 100))
        state.found.mayhem_gauge = gname
    else
        state.found.mayhem_gauge = false
    end
    local on = nil
    for _, n in ipairs({ "get_IsMayhem", "get_IsMayhemMode", "isMayhemMode", "_IsMayhem", "_IsMayhemMode", "_MayhemMode" }) do
        local v
        if n:sub(1, 1) == "_" then v = field(c, n) else v = call(c, n) end
        if type(v) == "boolean" then
            on = v
            state.found.mayhem_on = n
            break
        end
    end
    if on == nil then state.found.mayhem_on = false end
    out.merc_mayhem_on = on
    local stock, sname = number_of(c, { "get_MayhemStock", "get_MayhemStockCount", "_MayhemStock", "_MayhemStockCount" })
    if stock then
        out.merc_mayhem_stock = math.floor(stock)
        state.found.mayhem_stock = sname
    else
        state.found.mayhem_stock = false
    end
    local kills, kname = number_of(c, { "get_KillCount", "get_Kill", "_KillCount", "_Kill", "_Kills" })
    if kills then
        out.merc_kills = math.floor(kills)
        state.found.merc_kills = kname
    else
        state.found.merc_kills = false
    end
    pcall(dump_merc, c)
end

-- The player's equipment: the first that says which weapon is in hand (the body's, the head's, or
-- the head object's by name, DualSense Companion's fallback); else the first found at all.
local function equipment(context)
    local first, first_how = nil, nil
    local scene = nil
    for _, how in ipairs({ "get_BodyGameObject", "get_HeadGameObject", "ch0a0z0_head" }) do
        local go
        if how:sub(1, 4) == "get_" then
            go = call(context, how)
        else
            scene = scene or current_scene()
            go = call(scene, "findGameObject(System.String)", how)
        end
        local e = component(go, "chainsaw.PlayerEquipment")
        if e then
            local id = tonumber(call(e, "get_EquipWeaponID()")) or tonumber(call(e, "get_EquipWeaponID"))
            if id and id >= 0 then
                state.found.equipment = how
                return e
            end
            first, first_how = first or e, first_how or how
        end
    end
    state.found.equipment = first_how and (first_how .. " (no weapon id)") or false
    return first
end

-- The inventory controller (it knows the equipped weapon's rounds): from the player, else the
-- InventoryManager's table (as DualSense Companion finds it; the Mercenaries need the last one).
local function inventory_controller()
    local player = call(singleton("chainsaw.PlayerManager"), "get_CurrentPlayer")
    local c = call(player, "get_InventoryController")
    if c then
        state.found.inventory = "PlayerManager"
        return c
    end
    player = call(singleton("chainsaw.CharacterManager"), "get_ManualPlayer")
    c = call(player, "get_InventoryController")
    if c then
        state.found.inventory = "ManualPlayer"
        return c
    end
    local table_ = field(singleton("chainsaw.InventoryManager"), "_ControllerTable")
    local it = call(call(table_, "get_Values"), "GetEnumerator")
    for _ = 1, 64 do -- bounded: never spin on a bad enumerator
        if not (it and call(it, "MoveNext")) then break end
        local controller = call(it, "get_Current")
        local ok, name = pcall(function() return controller:get_type_definition():get_full_name() end)
        if ok and name == "chainsaw.CsInventoryController" then
            state.found.inventory = "InventoryManager"
            return controller
        end
    end
    state.found.inventory = false
    return nil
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
    -- each (key, value) pair: through the dictionary's own enumerator (its _entries field isn't
    -- there in every build), else the _entries array
    local pairs_found = {}
    local it = call(table_, "GetEnumerator")
    for _ = 1, 64 do
        if not (it and call(it, "MoveNext")) then break end
        local cur = call(it, "get_Current")
        local key = call(cur, "get_Key") or field(cur, "key") or field(cur, "_key")
        local value = call(cur, "get_Value") or field(cur, "value") or field(cur, "_value")
        pairs_found[#pairs_found + 1] = { key, value }
    end
    if #pairs_found == 0 then
        local entries = field(table_, "_entries") or field(table_, "entries")
        local ok, items = pcall(function() return entries:get_elements() end)
        for _, entry in ipairs(ok and type(items) == "table" and items or {}) do
            pairs_found[#pairs_found + 1] = { field(entry, "key") or field(entry, "_key"), field(entry, "value") or field(entry, "_value") }
        end
    end
    for _, kv in ipairs(pairs_found) do
        local key, value = kv[1], kv[2]
        local okt, name = pcall(function() return value:get_type_definition():get_full_name() end)
        if key and okt and name == "chainsaw.KeyItemInventoryController" then
            local index = tonumber(field(key, "_Index"))
            who_cache.name = WHO[index] or (index and tostring(index)) or who_cache.name
            state.found.character = "_ControllerTable (" .. tostring(index) .. ")"
            return who_cache.name
        end
    end
    state.found.character = #pairs_found > 0 and ("no key-item controller in " .. #pairs_found .. " entries") or false
    return who_cache.name
end

local function read_state()
    local out = {}
    local context = player_context()
    out.in_game = context ~= nil
    state.found.player = context ~= nil and "getPlayerContextRef" or false
    out.character = who_is_playing()

    local hp_obj = call(context, "get_HitPoint")
    local hp = tonumber(call(hp_obj, "get_CurrentHitPoint"))
    local max = tonumber(call(hp_obj, "get_DefaultHitPoint"))
    if hp and max and max > 0 then
        out.current_hp, out.max_hp = hp, max
        local r = hp / max
        out.health_state = (r <= 0.25 and "Danger") or (r <= 0.5 and "Caution") or "Fine"
    end

    local gear = equipment(context)
    local weapon = tonumber(call(gear, "get_EquipWeaponID()")) or tonumber(call(gear, "get_EquipWeaponID"))
    out.weapon_id = weapon
    local controller = inventory_controller()
    -- The equipped item's rounds. When the weapon id is missing (-1: the Mercenaries' equipment
    -- may not say), an item counts as a gun once it has held a round (a knife never does).
    local item = controller and (call(controller, "getEquippedWeapon") or call(controller, "getEquippedWeapon", 0))
    local ammo = tonumber(call(item, "get_CurrentAmmoCount"))
    state.found.ammo = ammo ~= nil and "get_CurrentAmmoCount" or (item and "no ammo count" or "no equipped weapon")
    local key, item_addr = weapon, nil
    if not (weapon and weapon >= 0) and item then
        local oka, addr = pcall(item.get_address, item)
        item_addr = oka and tonumber(addr) or nil
        key = "item " .. tostring(item_addr)
    end
    local known = weapon and weapon >= 0
    local family = known and math.floor(weapon / 100) or nil
    local maybe_gun = is_gun(weapon)
        or (not known and ammo ~= nil and (ammo > 0 or (state.max_seen[key] or 0) > 0))
    if known and (family == 50 or family == 54) then maybe_gun = false end
    if maybe_gun and controller then
        if ammo then
            -- the item's own address stands in for a missing id (so a reload still reads as one)
            out.weapon_id = known and weapon or item_addr
            weapon = key
            out.weapon_ammo = ammo
            local cap = tonumber(first_of("magazine", item, { "get_AmmoCapacity", "get_MaxAmmoCount", "getMaxAmmoCount",
                                                              "get_CurrentAmmoCapacity" }))
            local seen = math.max(state.max_seen[weapon] or 0, ammo)
            state.max_seen[weapon] = seen
            -- a capacity that can't be the magazine (less than seen, or huge) is ignored
            out.weapon_max_ammo = (cap and cap >= seen and cap <= 250) and cap or seen
        end
        local reloading = first_of("reloading", equipment(context), { "get_IsReloading", "get_IsReload", "isReloading" })
        out.is_reloading = reloading == true
    elseif known then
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
    read_mercenaries(out)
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
