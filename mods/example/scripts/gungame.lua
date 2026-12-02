-- Gun Game: everyone starts with the same gun, and every kill gives you the
-- next one. The first player to get a kill with the last weapon wins.
local order = { "machinegun", "shotgun", "flak", "rocket", "grenade", "shock", "lightning", "railgun", "hammer" }
local level = {}

local function arm(p)
    local lvl = level[p.id] or 1
    strafe.strip_weapons(p.id)
    strafe.set_weapon(p.id, order[lvl])
end

strafe.on("spawn", function(p) arm(p) end)

strafe.on("kill", function(killer, victim, weapon, tricks)
    local lvl = (level[killer.id] or 1) + 1
    if lvl > #order then
        strafe.banner(killer.name .. " wins Gun Game!")
        for id, _ in pairs(level) do level[id] = 1 end
        for _, p in ipairs(strafe.players()) do
            if p.alive then arm(p) end
        end
        return
    end
    level[killer.id] = lvl
    strafe.tell(killer.id, "Level " .. lvl .. "/" .. #order .. ": " .. order[lvl])
    arm(killer)
end)

strafe.on("join", function(p)
    strafe.tell(p.id, "Gun Game! Every kill gives you the next weapon.")
end)
strafe.on("leave", function(p) level[p.id] = nil end)
