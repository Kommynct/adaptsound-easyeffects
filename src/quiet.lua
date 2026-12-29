-- Only run in a separate wpexec client. Bind to live playback proxies:
-- the server can reuse a short notification's numeric id immediately.
local cfg = (...):parse()
local streams = ObjectManager {
  Interest { type = "node", Constraint { "media.class", "=", "Stream/Output/Audio" } }
}
local player
local limits = {}
local key = "channelmix.max-volume"

-- A softMute write can switch PipeWire away from the app's channel gains.
-- Temporarily clamp its mixer instead. This leaves both sets of volumes
-- and both mute flags intact, including adjustments during the test.
local function clamp(node, value)
  node:set_param("Props", Pod.Object {
    "Spa:Pod:Object:Param:Props", "Props",
    params = Pod.Struct { key, Pod.Float(value) }
  })
end

local function quiet(node)
  if not player or node == player then return end
  for pod in node:iterate_params("Props") do
    local p = pod:parse().properties
    local args = p.params or {}
    local mix = {}
    for i = 1, #args - 1, 2 do mix[args[i]] = args[i+1] end
    local limit = mix[key]
    if p.mute == false and p.softMute ~= true and mix["channelmix.disable"] == false
        and mix["channelmix.min-volume"] == 0 and type(limit) == "number" and limit > 0 then
      limits[node.properties["object.serial"]] = limit
      clamp(node, 0)
    end
  end
end

local function watch(node)
  if node == player then return end
  quiet(node)
  node:connect("params-changed", function (n, name)
    if name == "Props" then quiet(n) end
  end)
end

streams:connect("object-added", function (_, node)
  if player then watch(node) end
end)
streams:connect("object-removed", function (_, node)
  limits[node.properties["object.serial"]] = nil
  if node ~= player then return end
  -- The pw-cat node also disappears on EOF if the terminal closes.
  player = nil
  for n in streams:iterate() do
    local limit = limits[n.properties["object.serial"]]
    if limit then clamp(n, limit) end
  end
  Core.sync(function () Core.quit() end)
end)
streams:connect("installed", function ()
  if Core.get_info().cookie == tonumber(cfg.server) then
    for node in streams:iterate() do
      if node.properties["object.serial"] == cfg.serial then player = node end
    end
  end
  if not player then Core.quit() return end
  for node in streams:iterate() do watch(node) end
end)
streams:activate()
