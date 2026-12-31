# Making a mod for Stilwater (format 1)

A mod is a folder with a small text file in it. Put it into `mods` next to stilwater.exe and it shows up in the main menu
under MODS. No rebuild, no programming, no special tools: a text editor, a paint program and (for models) Blender are enough.

Contents: 1 Your first mod | 2 mod.toml | 3 Modder tools | 4 Textures | 5 Props | 6 Buildings | 7 Missions | 8 Scripts |
9 Game files | 10 When it does not work | 11 Rules | 12 Sharing

Two examples to copy: `mods/example-mod` (mission + script) and `mods/example-world` (billboard + traffic cones).

## 1. Your first mod: five minutes

1. Next to stilwater.exe open the folder `mods` (make it if it is not there). Make a folder in it: `my-first-mod`.
2. In it make a text file `mod.toml`:

        format = 1
        id = "my-first-mod"
        name = "My First Mod"
        author = "Your Name"
        game = "sr1"
        description = "Says hello."

3. In it make a folder `scripts` with a text file `main.lua`:

        function on_key(key)
          if key == "J" then
            stilwater.message("Hello from my mod!")
          end
        end

4. Start Stilwater, choose MODS, select My First Mod, press Enter: ON. Go back, NEW GAME or LOAD GAME, press J in the game.

You can add a folder while the game runs: go to the main menu and open MODS again. Changes *inside* a mod that is already loaded
(a model, a picture, a script) need a restart of Stilwater.

(Windows hides file endings. If the file is really called `mod.toml.txt`, the menu says "file not found": in Explorer turn on
View > Show > File name extensions.)

## 2. mod.toml

    format = 1                     # always 1 for now                                  (required)
    id = "my-mod"                  # the same as the folder name: a-z 0-9 _ -
    name = "My Mod"                # shown in the menu, up to 40 letters
    author = "Your Name"
    version = "1.0"
    game = "sr1"                   # "sr1", "sr2" or "both"                            (required)
    description = """
    What it does. As long as you like,
    over several lines."""
    preview = "preview.png"        # picture for the menu, 16:9, at most 2048 x 2048
    default = false                # true = on until the player turns it off (mods with a script always start off)
    order = 100                    # when two mods change the same thing, the higher number wins
    requires = []                  # ids of mods it needs, e.g. ["other-mod"]: turned on together with yours
    conflicts = []                 # ids of mods it does not work with: turned off when yours is turned on

Unknown keys are ignored with a note in stilwater.log, so a mod for a later version still loads.
A folder whose name starts with `_` or `.` is not read: handy for unfinished work.

The folders of a mod, all optional:

    my-mod/
      mod.toml
      preview.png
      textures/      pictures that replace pictures of the game                section 4
      props/         models that replace street props                          section 5
      buildings/     new things in the city                                    section 6
      missions/      missions with a start marker                              section 7
      scripts/       main.lua                                                  section 8
      files/         changed tables of the game                                section 9

`game = "sr2"` mods are listed under SAINTS ROW 2, but no kind of content does anything in Saints Row 2 yet.

## 3. Modder tools: what is that thing called?

Make an empty folder `modinfo` next to stilwater.exe. As long as it is there:

* **P in the game** looks at the middle of the screen and writes to `modinfo/modinfo.txt`:

        you stand at    -463.00 -3.95 -70.00   facing 180   (hour 12.0)
        you look at     -463.10 -2.10 -57.40
        chunk           sr_chunk10
        object          A01_apartment02
        texture         A01_brick05_co
        texture         A01_window03_gl

  The game's pictures of that object are saved as `modinfo/textures/<name>.png`. A picture that is already there is never
  overwritten.
* **modinfo/want.txt**: write names into it, one per line, and start the game. Textures (`A01_brick05_co`) go to
  `modinfo/textures/`, game files (`weapons.xtbl`) to `modinfo/files/`. `modinfo/want_result.txt` says what was found.

Positions are `x y z` in metres, y is up. *Facing* is in degrees; 0 looks along -z, 90 along -x, 180 along +z, -90 along +x.
All parts of a mod use these numbers, so you can copy them from modinfo.txt.

These pictures and files belong to the game: use them to work on, and share only what you made.

## 4. Textures

`textures/<name>.png` replaces the game's picture with that name, everywhere in the city. Pictures of people, cars and weapons
can not be replaced yet.

1. In the game look at a wall, press P.
2. Copy `modinfo/textures/A01_brick05_co.png` to `mods/my-mod/textures/` and paint on it. Keep the name.
3. MODS: ON, then load a game.

Any size up to 4096 x 4096 works, also larger than the original; keep the shape (width : height). Transparent stays transparent:
save as PNG with alpha. The part of the name after the last dot does not matter (`.tga` and `.tgn` pictures have the same rule;
normal maps `.tgn` are not saved by the P key).

## 5. Props

`props/<part of a name>.obj` replaces every street prop whose object name contains that part. `props/hydrant.obj` = all fire
hydrants, because their names are like `ar_c10_fireHydrantA30` (P key). It works for things that can be knocked over: hydrants,
lamp posts, signs, bins, benches, newspaper boxes.

The model stands where the old one stood and is scaled to its height. Weight and behaviour stay those of the old prop.
Models: see "Models from Blender" in the next section. An old `.swpm` model works too.

## 6. Buildings and other new things in the city

One text file per thing, `buildings/<name>.bld`:

    # a billboard
    mesh  billboard.obj            # what you see
    col   billboard_col.obj        # what you bump into (a simple model; may be the same file as mesh)
    place -463 -3.95 -57 0         # x y z facing [scale]: where the model's own zero point goes

That is all. Stand where the thing shall be, press P, copy the numbers after "you stand at".
Everything else is optional:

    dist 250                       # not drawn farther away than this many metres (default 1500)
    glow picture 1.0               # the material "picture" shines at night (30 % by day)
    shade 0.6                      # the whole model is lit from inside: 0.6 = a lit room, 1 = a glowing panel
    light x y z r g b radius strength      # a lamp (at night and by day), at most 12 near the player
    navcut x0 z0 x1 z1             # nobody walks through this rectangle (footprint of your building)
    remove sr_chunk10 NameOfAnObject #5199 # takes objects of the game away: chunk, then names or #numbers as the P key shows
                                   # them. Take them also out of the far view: remove sr_chunk10_al al_NameOfAnObject
    door door.obj name x y z facing side width height   # a swinging door, see mods/bowling/buildings/bowling_int.bld
    host sr_chunk10                # which chunk carries the collision (left out: found by itself)

`place` moves mesh and col. `light`, `navcut`, `clip` and `door` are always city positions.
mods/bowling is a complete building with a room inside.

### Models from Blender

* 1 unit = 1 metre. The side that shall look at the player when he stands in front (the front of the model) points to -Y in
  Blender, which is Blender's normal front view.
* File > Export > Wavefront (.obj): Forward Axis **-Z**, Up Axis **Y**, Triangulated Mesh on, Materials on. Apply Modifiers on.
* You get `thing.obj` + `thing.mtl`. Copy both, and every picture the model uses, into the same folder of your mod. Pictures must
  be PNG. A full path in the .mtl is fine: the game then looks for the picture beside the model.
* One picture per material (Base Color). A material without a picture gets its plain colour.
* Material names can do something: a name with `glass` in it is see-through glass, a name with `_cut` uses the picture's
  transparency for holes (fences, leaves).
* Faces are seen from one side only. If parts are missing, turn the normals round (Blender: Edit mode, A, Shift N).
* Limits: 1,000,000 points and triangles per model, 256 materials, pictures up to 4096 x 4096.

## 7. Missions

`missions/<name>.txt`. The marker stands in the city when the mod is on; the player steps into it and presses E.

    title = Trouble at the lot
    objective = kill               # kill = take out the actor, goto = reach the goal
    start = -479 -3.9 -70 0        # x y z facing of the marker
    actor = -479 -3.9 -84 180      # kill: the target. goto: somebody who stands there (optional)
    actor_type = LC_X_M_Thug1-01   # who: see "Character types"
    goal = -420 -3.9 -84           # goto: the place to reach
    goal_radius = 4                # metres
    text = Take out the Carnal.    # line on the screen
    cash = 500                     # up to 100000
    respect = 100                  # up to 10000

The story mission that was waiting comes back when yours is over. Several files = several markers.

### Character types
The names in `character.xtbl` (want.txt gets you the file). Some that always work:
`LC_X_M_Thug1-01`, `LC_X_M_Killa1-01` (Los Carnales), `VK_X_M_Killa1-02` (Vice Kings), `WR_X_M_Thug1-01`, `WR_X_F_Thug1-01`
(Westside Rollerz), `TS_X_M_Thug1-01`, `TS_X_M_Thug2-01` (Saints).

## 8. Scripts

`scripts/main.lua` is Lua 5.1. Functions you may write; the game calls them:

    function on_start()       -- a game was started or loaded (the script begins from the top each time)
    function on_tick(dt)      -- every frame; dt = seconds since the last one
    function on_key(key)      -- a key was pressed: "J", "5", "F4", "Space", "ArrowUp" ...

What you can use (all in the table `stilwater`):

    message("text")                 text on the screen for 5 seconds
    prompt("text")                  text on the screen in this frame only (call it in on_tick)
    log("text")                     a line in stilwater.log
    player()                        table: x, y, z, facing, health (0-100), cash, in_vehicle
    distance_to(x, y, z)            metres from the player
    hour()      set_hour(h)         time of day, 0 to 24
    heal()                          full health
    give_cash(n)                    a negative n takes money
    teleport(x, y, z, facing)       not in a car
    spawn_person(type, x, y, z, facing, hostile)     hostile = true: attacks the player. The 17th replaces the first.
    spawn_car(x, y, z, facing)      at most 8 per game; they stay after LOAD GAME until
                                    Stilwater is closed

Free keys: I J L M O U and the numbers the game does not use. K, P, T, V, H, F1, F5, F8, F9, F10 (trainer; Shift+F10 = director) already do something.

A complete script:

    local spot = { x = -479, y = -3.9, z = -70 }

    function on_tick(dt)
      if stilwater.distance_to(spot.x, spot.y, spot.z) < 3 then
        stilwater.prompt("Press J for a surprise")
      end
    end

    function on_key(key)
      if key == "J" and stilwater.distance_to(spot.x, spot.y, spot.z) < 3 then
        stilwater.spawn_person("LC_X_M_Thug1-01", spot.x + 3, spot.y, spot.z, 90, true)
      end
    end

A script runs in a box: no files, no internet, no other programs, no `require`, `load`, `os`, `io`, `pcall`; of the string
functions not the ones with patterns (`string.find` looks for plain text). 16 MB of memory and a time limit per call. A script that
makes a mistake or never ends is stopped, the game goes on, and the menu shows the reason. Mods with a script are never on by
themselves: the player has to turn them on.

## 9. Game files

`files/<name>` replaces a table of the game (`.xtbl`, `.cts`, `.txt`), e.g. `files/weapons.xtbl`. Get the original with want.txt,
change it with a text editor, keep the name. The whole file is replaced: two mods that change the same file do not mix, the higher
`order` wins. Tables are read when Stilwater starts, so the menu asks for a restart after this kind of mod is turned on or off.
Scripts of the game (`.lua`) can not be replaced.

## 10. When it does not work

* The MODS menu shows ERROR and the reason; press Enter on it for the whole text. WAITING = it needs another mod.
* Problems inside a model, picture, mission or script are found when the game loads them: go back to MODS after playing.
* `stilwater.log` has everything: look for `mods175` and `modinfo`.
* Nothing changed? The choice is used at NEW GAME and LOAD GAME, not in a game that is already running.
* The thing is not there? Check `place`: y is the height of the ground (the P key gives it).
* You fall through it? It has no `col` line.

## 11. Rules

All files must be inside the mod's own folder: no `..`, no full paths, no links that lead out. Limits: models 64 MB (.obj) or
192 MB (.swpm), pictures 32 MB, scripts 1 MB, tables 32 MB. No programs or DLLs, they are never loaded.
The player's choices are in `mods.txt` next to stilwater.exe.

## 12. Sharing

Zip the folder (`my-mod/...`, with mod.toml directly in it). The other player unpacks it into his `mods` folder. Give only things
you made yourself or may give away; name the people whose work you use in `description`.
