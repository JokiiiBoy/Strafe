-- Low gravity and higher jumps. Copy into plugins/ to enable.
strafe.set("gravity", "7")
strafe.set("jumpspeed", "6")
strafe.on("join", function(p) strafe.tell(p.id, "Low gravity is on - fly!") end)
