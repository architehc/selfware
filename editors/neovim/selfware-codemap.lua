-- selfware-codemap.lua
-- Neovim plugin for browsing and selecting nodes from codegraph.json.
--
-- Requirements: telescope.nvim
-- Install: symlink or copy this file into ~/.config/nvim/lua/selfware-codemap.lua
-- then `require("selfware-codemap").setup()` in your init.lua.

local M = {}

local MAX_CODEGRAPH_BYTES = 32 * 1024 * 1024
local uv = vim.uv or vim.loop

-- ---------------------------------------------------------------------------
-- State
-- ---------------------------------------------------------------------------

--- Parsed codegraph (table).  Loaded lazily on first use.
M._graph = nil
M._graph_root = nil

--- Context set: map of node_id -> node table.
M._context = {}

--- Token budget (configurable).
M._budget = 128000

-- ---------------------------------------------------------------------------
-- Graph loading
-- ---------------------------------------------------------------------------

--- Candidate codegraph.json locations relative to the workspace root
--- (checked in the same order as VS Code and JetBrains: <root>/codegraph.json,
--- then <root>/.selfware/codegraph.json).
local function graph_candidates()
    local root = vim.fn.getcwd()
    return root, {
        { path = root .. "/codegraph.json", subdir = nil },
        { path = root .. "/.selfware/codegraph.json", subdir = root .. "/.selfware" },
    }
end

--- Resolve the first regular, non-symlink codegraph.json within workspace root.
local function resolve_regular_graph_path(root, candidates)
    local refused_reason = nil
    for _, cand in ipairs(candidates) do
        local subdir_ok = true
        if cand.subdir then
            local dir_st = uv.fs_lstat(cand.subdir)
            if not dir_st then
                subdir_ok = false
            elseif dir_st.type == "link" or dir_st.type ~= "directory" then
                refused_reason = "selfware-codemap: refusing symlink or non-directory " .. cand.subdir
                subdir_ok = false
            end
        end
        if subdir_ok then
            local st = uv.fs_lstat(cand.path)
            if st then
                if st.type == "link" or st.type ~= "file" then
                    refused_reason = "selfware-codemap: refusing symlink or non-regular file " .. cand.path
                else
                    return cand.path, st, nil
                end
            end
        end
    end
    return nil, nil, refused_reason
end

--- (Re)load codegraph.json into M._graph.
function M.load_graph()
    local root, candidates = graph_candidates()
    M._graph = nil
    M._graph_root = root

    if not uv or not uv.fs_lstat then
        vim.notify("selfware-codemap: libuv fs_lstat unavailable", vim.log.levels.ERROR)
        return
    end

    local root_st = uv.fs_lstat(root)
    if not root_st or root_st.type == "link" or root_st.type ~= "directory" then
        vim.notify("selfware-codemap: refusing symlink or invalid workspace root " .. root, vim.log.levels.ERROR)
        return
    end

    local path, st, refused_reason = resolve_regular_graph_path(root, candidates)
    if not path or not st then
        if refused_reason then
            vim.notify(refused_reason, vim.log.levels.ERROR)
        else
            vim.notify(
                "selfware-codemap: cannot read " .. root .. "/codegraph.json or " .. root .. "/.selfware/codegraph.json",
                vim.log.levels.WARN
            )
        end
        return
    end
    if (st.size or 0) > MAX_CODEGRAPH_BYTES then
        vim.notify("selfware-codemap: refusing codegraph.json larger than 32 MiB", vim.log.levels.ERROR)
        return
    end

    local fd = uv.fs_open(path, "r", 292)
    if not fd then
        vim.notify("selfware-codemap: cannot open " .. path, vim.log.levels.WARN)
        return
    end
    local fst = uv.fs_fstat(fd)
    if not fst or fst.type ~= "file" or (fst.size or 0) > MAX_CODEGRAPH_BYTES then
        uv.fs_close(fd)
        vim.notify("selfware-codemap: refusing unsafe or oversized codegraph.json", vim.log.levels.ERROR)
        return
    end
    local raw = uv.fs_read(fd, fst.size or 0, 0)
    uv.fs_close(fd)

    if not raw or #raw > MAX_CODEGRAPH_BYTES then
        vim.notify("selfware-codemap: cannot read " .. path, vim.log.levels.WARN)
        return
    end

    local ok, parsed = pcall(vim.fn.json_decode, raw)
    if ok and type(parsed) == "table" then
        M._graph = parsed
    else
        vim.notify("selfware-codemap: failed to parse codegraph.json", vim.log.levels.ERROR)
    end
end

--- Return the nodes list from the graph, loading if needed.
local function nodes()
    local root = vim.fn.getcwd()
    if not M._graph or M._graph_root ~= root then
        M.load_graph()
    end
    local list = (M._graph or {}).nodes
    if type(list) ~= "table" then
        return {}
    end
    return list
end

-- ---------------------------------------------------------------------------
-- Context tracking
-- ---------------------------------------------------------------------------

--- Total tokens currently in the context set.
local function context_tokens()
    local total = 0
    for _, node in pairs(M._context) do
        total = total + (node.tokens or 0)
    end
    return total
end

--- Add a node to the context set.
function M.context_add(node)
    if not node or not node.id then return end
    M._context[node.id] = node
    vim.notify(string.format("+ %s (%d tok) | budget %d/%d",
        node.id, node.tokens or 0, context_tokens(), M._budget))
end

--- Remove a node from the context set.
function M.context_remove(node_id)
    if M._context[node_id] then
        M._context[node_id] = nil
        vim.notify(string.format("- %s | budget %d/%d",
            node_id, context_tokens(), M._budget))
    end
end

-- ---------------------------------------------------------------------------
-- Inspect (floating window)
-- ---------------------------------------------------------------------------

local function split_sanitized_lines(raw_lines)
    local out = {}
    for _, entry in ipairs(raw_lines) do
        local normalized = tostring(entry):gsub("\r\n", "\n"):gsub("\r", "\n")
        for part in (normalized .. "\n"):gmatch("(.-)\n") do
            table.insert(out, part)
        end
    end
    return out
end

function M.inspect(node)
    if not node then return end

    local raw_lines = {
        "Node: " .. tostring(node.id or "?"),
        "Kind: " .. tostring(node.kind or "?"),
        "File: " .. tostring(node.file or "?"),
        "Tokens: " .. tostring(node.tokens or 0),
        "",
        "Dependencies:",
    }
    if type(node.deps) == "table" then
        for _, dep in ipairs(node.deps) do
            table.insert(raw_lines, "  -> " .. tostring(dep))
        end
    end

    local lines = split_sanitized_lines(raw_lines)

    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)

    local width = math.min(60, math.max(20, vim.o.columns - 4))
    local height = math.max(1, math.min(#lines, math.max(1, vim.o.lines - 4)))
    local row = math.max(0, math.floor((vim.o.lines - height) / 2))
    local col = math.max(0, math.floor((vim.o.columns - width) / 2))

    vim.api.nvim_open_win(buf, true, {
        relative = "editor",
        width = width,
        height = height,
        row = row,
        col = col,
        style = "minimal",
        border = "rounded",
    })
end

-- ---------------------------------------------------------------------------
-- Telescope picker
-- ---------------------------------------------------------------------------

function M.open_codemap()
    local ok, pickers = pcall(require, "telescope.pickers")
    if not ok then
        vim.notify("selfware-codemap: telescope.nvim required", vim.log.levels.ERROR)
        return
    end
    local finders = require("telescope.finders")
    local conf = require("telescope.config").values
    local actions = require("telescope.actions")
    local action_state = require("telescope.actions.state")

    local items = {}
    for _, node in ipairs(nodes()) do
        table.insert(items, {
            display = string.format("[%s] %s  (%d tok)",
                node.kind or "?", node.id or "?", node.tokens or 0),
            node = node,
            ordinal = node.id or "",
        })
    end

    pickers.new({}, {
        prompt_title = "Selfware Code Map",
        finder = finders.new_table({
            results = items,
            entry_maker = function(item)
                return {
                    value = item,
                    display = item.display,
                    ordinal = item.ordinal,
                }
            end,
        }),
        sorter = conf.generic_sorter({}),
        attach_mappings = function(prompt_bufnr, map)
            -- Enter = inspect
            actions.select_default:replace(function()
                local sel = action_state.get_selected_entry()
                actions.close(prompt_bufnr)
                if sel then M.inspect(sel.value.node) end
            end)
            -- <C-a> = add to context
            map("i", "<C-a>", function()
                local sel = action_state.get_selected_entry()
                if sel then M.context_add(sel.value.node) end
            end)
            -- <C-d> = remove from context
            map("i", "<C-d>", function()
                local sel = action_state.get_selected_entry()
                if sel then M.context_remove(sel.value.node.id) end
            end)
            return true
        end,
    }):find()
end

-- ---------------------------------------------------------------------------
-- Statusline component
-- ---------------------------------------------------------------------------

--- Returns a string suitable for lualine or a manual statusline.
function M.statusline()
    local used = context_tokens()
    return string.format("ctx %d/%d tok", used, M._budget)
end

-- ---------------------------------------------------------------------------
-- Setup
-- ---------------------------------------------------------------------------

function M.setup(opts)
    opts = opts or {}
    M._budget = opts.budget or M._budget

    -- Keybindings (normal mode, buffer-local = false)
    vim.keymap.set("n", "<leader>cm", M.open_codemap, { desc = "Code Map: open" })
    vim.keymap.set("n", "<leader>ca", function()
        -- Quick-add: find the node whose file matches the current buffer
        local file = vim.fn.expand("%:p")
        for _, node in ipairs(nodes()) do
            if node.file and vim.endswith(file, node.file) then
                M.context_add(node)
                return
            end
        end
        vim.notify("selfware-codemap: no graph node for this file", vim.log.levels.INFO)
    end, { desc = "Code Map: add to context" })
    vim.keymap.set("n", "<leader>cr", function()
        local file = vim.fn.expand("%:p")
        for _, node in ipairs(nodes()) do
            if node.file and vim.endswith(file, node.file) then
                M.context_remove(node.id)
                return
            end
        end
    end, { desc = "Code Map: remove from context" })
    vim.keymap.set("n", "<leader>ci", function()
        local file = vim.fn.expand("%:p")
        for _, node in ipairs(nodes()) do
            if node.file and vim.endswith(file, node.file) then
                M.inspect(node)
                return
            end
        end
        vim.notify("selfware-codemap: no graph node for this file", vim.log.levels.INFO)
    end, { desc = "Code Map: inspect" })
end

return M
