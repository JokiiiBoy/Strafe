-- Vampire: dealing damage heals you by half of it. Copy into plugins/ to enable.
strafe.on("damage", function(attacker, victim, damage, weapon)
    if attacker ~= victim then
        local a = strafe.player(attacker)
        if a and a.alive then
            strafe.set_health(attacker, math.min(150, a.health + math.floor(damage / 2)))
        end
    end
end)
