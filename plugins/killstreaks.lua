-- Rewards ending someone's killing spree with bonus points.
-- (The game itself announces first blood, multi-kills and sprees.)
local streak = {}

strafe.on("kill", function(killer, victim, weapon, tricks)
    local ended = streak[victim.id] or 0
    if ended >= 5 then
        strafe.say(killer.name .. " ended " .. victim.name .. "'s " .. ended .. "-kill spree!")
        strafe.add_score(killer.id, 25 * math.floor(ended / 5))
    end
    streak[victim.id] = 0
    streak[killer.id] = (streak[killer.id] or 0) + 1
end)

strafe.on("death", function(victim, cause) streak[victim.id] = 0 end)
strafe.on("leave", function(p) streak[p.id] = nil end)
