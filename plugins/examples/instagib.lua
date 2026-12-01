-- Instagib: everyone has only the shock rifle, and every hit kills.
-- Copy into plugins/ to enable.
strafe.on("spawn", function(p)
    strafe.strip_weapons(p.id)
    strafe.give_weapon(p.id, "Shock Rifle", 999)
    strafe.give_weapon(p.id, "Translocator")
    strafe.set_weapon(p.id, "Shock Rifle")
end)

strafe.on("damage", function(attacker, victim, damage, weapon)
    if attacker == victim then return 0 end -- no self damage
    if weapon == "Shock Rifle" then return 1000 end
    return 0
end)
