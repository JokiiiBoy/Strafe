-- Minimal HUD: a dot crosshair, health/armor/ammo bars in the corner and a
-- big speedometer. Copy into ~/.config/strafe/hud/ to use it.
hud.hide("crosshair")
hud.hide("speedometer")

hud.on("draw", function(v, ui)
    local w, h = ui.width(), ui.height()
    if not v.alive then return end
    -- Dot crosshair with an outline.
    ui.rect(w / 2 - 3, h / 2 - 3, 6, 6, 0, 0, 0, 0.7)
    ui.rect(w / 2 - 2, h / 2 - 2, 4, 4, 0.3, 1, 0.5, 1)
    -- Bars: health (red), armor (yellow), ammo (blue).
    local x, y = 24, h - 150
    local function bar(label, value, max, r, g, b)
        ui.rect(x, y, 160, 14, 0, 0, 0, 0.6)
        ui.rect(x + 2, y + 2, 156 * math.min(value / max, 1), 10, r, g, b, 0.9)
        ui.text(x + 168, y + 1, 12, label .. " " .. value)
        y = y + 20
    end
    bar("HP", v.health, 100, 1, 0.25, 0.2)
    bar("AR", v.armor, 200, 1, 0.85, 0.3)
    bar(v.weapon, v.ammo, 150, 0.4, 0.7, 1)
    -- Speed, big and centered under the crosshair; green when fast.
    local fast = v.speed > 400
    ui.text(w / 2 - 30, h / 2 + 60, 22, string.format("%d", math.floor(v.speed)), fast and 0.4 or 1, 1, fast and 0.5 or 1, 0.9)
end)
