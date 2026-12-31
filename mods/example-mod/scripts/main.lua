-- Stilwater script example. Everything the game offers is in the table "stilwater".
local waited = 0
local greeted = false

function on_tick(dt)
  waited = waited + dt
  if not greeted and waited > 3 then
    greeted = true
    stilwater.message("Example Mod is on. Press J for cash and a full health bar.")
  end
end

function on_key(key)
  if key == "J" then
    stilwater.give_cash(100)
    stilwater.heal()
    stilwater.message("Here you go. You have $" .. (stilwater.player().cash + 100) .. " now.")
  end
end
