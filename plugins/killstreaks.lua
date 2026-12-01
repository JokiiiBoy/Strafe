-- Announces killing sprees and rewards them with bonus points.
local streak = {}
local names = { [3] = "KILLING SPREE", [5] = "RAMPAGE", [8] = "DOMINATING", [12] = "UNSTOPPABLE", [16] = "LEGENDARY" }

strafe.on("kill", function(killer, victim, weapon, tricks)
    local ended = streak[victim.id] or 0
    if ended >= 3 then
        strafe.say(killer.name .. " ended " .. victim.name .. "'s " .. ended .. "-kill streak!")
        strafe.add_score(killer.id, 25 * math.floor(ended / 3))
    end
    streak[victim.id] = 0
    local n = (streak[killer.id] or 0) + 1
    streak[killer.id] = n
    if names[n] then
        strafe.banner(killer.name .. " is on a " .. names[n] .. "!")
        strafe.add_score(killer.id, 50)
    end
end)

strafe.on("death", function(victim, cause) streak[victim.id] = 0 end)
strafe.on("leave", function(p) streak[p.id] = nil end)
