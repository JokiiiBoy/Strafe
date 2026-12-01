-- Greets players and adds a few chat commands.
local commands = {
    ["!help"] = "Commands: !help !stats !time !top",
}

strafe.on("join", function(p)
    if not p.bot then
        strafe.tell(p.id, "Welcome to " .. strafe.map() .. ", " .. p.name .. "! Type !help in chat (Y).")
    end
end)

strafe.on("chat", function(p, text)
    if text == "!help" then
        strafe.tell(p.id, commands["!help"])
        return false -- handled: don't show the command to everyone
    elseif text == "!stats" then
        local me = strafe.player(p.id)
        strafe.tell(p.id, string.format("%s: %d kills, %d deaths, %d points", me.name, me.kills, me.deaths, me.score))
        return false
    elseif text == "!time" then
        strafe.tell(p.id, string.format("Server has been up for %d minutes", math.floor(strafe.time() / 60)))
        return false
    elseif text == "!top" then
        local list = strafe.players()
        table.sort(list, function(a, b) return a.score > b.score end)
        for i = 1, math.min(3, #list) do
            strafe.tell(p.id, string.format("%d. %s - %d", i, list[i].name, list[i].score))
        end
        return false
    end
end)
