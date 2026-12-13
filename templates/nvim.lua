-------------------------------------------------------------------------------
-- bureau's project-local Neovim settings.
--
-- Neovim reads this file only when `exrc` is enabled and the file is trusted:
--
--     vim.opt.exrc = true
--
-- Add that line to your init.lua, then open Neovim in this repository and
-- approve the trust prompt. See `:help exrc`.
--
-- The settings apply to Markdown buffers under this repository only. They are
-- not inherited by a window showing some other file.
-------------------------------------------------------------------------------

-- `source` can be relative (`:luafile .nvim.lua`), so make the directory
-- absolute before it is used as a prefix.
local source = debug.getinfo(1, "S").source:sub(2)
local root = vim.fs.normalize(vim.fn.fnamemodify(source, ":p:h"))

-- Name both the augroup and the fold function after the repository, so two
-- bureau repositories in one session do not overwrite each other.
local hash = vim.fn.sha256(root):sub(1, 16)
local group_name = "BureauNotes_" .. hash
local fold_function = "bureau_notes_fold_" .. hash
local group = vim.api.nvim_create_augroup(group_name, { clear = true })

-- The width of a run of leading whitespace, with a tab advancing to the next
-- four-column stop, matching how `bureau tasks` reads nesting.
local function columns(whitespace)
    local width = 0
    for index = 1, #whitespace do
        if whitespace:sub(index, index) == "\t" then
            width = width + 4 - (width % 4)
        else
            width = width + 1
        end
    end
    return width
end

-- Whether `path` is `directory` or sits below it. Both are normalized, and
-- Windows compares case-insensitively.
local function under(path, directory)
    path = vim.fs.normalize(path)
    directory = vim.fs.normalize(directory)
    if vim.fn.has("win32") == 1 then
        path, directory = path:lower(), directory:lower()
    end

    local prefix = directory
    if prefix:sub(-1) ~= "/" then
        prefix = prefix .. "/"
    end
    return path == directory or path:sub(1, #prefix) == prefix
end

-- The fence `line` opens or closes, matching `src/fence.rs`: at most three
-- spaces of indentation, then three or more backticks or tildes.
local function fence_run(line)
    local indent = #(line:match("^( *)") or "")
    if indent > 3 then
        return nil
    end

    local rest = line:sub(indent + 1)
    local character = rest:sub(1, 1)
    if character ~= "`" and character ~= "~" then
        return nil
    end

    local run = rest:match("^" .. character .. "+")
    if not run or #run < 3 then
        return nil
    end

    return character, #run, rest:sub(#run + 1)
end

-- One fold level per line: headings set the base level, and indentation nests
-- relative to the lines above it, the way `bureau tasks` nests bullets.
local function fold_levels(buffer)
    local lines = vim.api.nvim_buf_get_lines(buffer, 0, -1, false)
    local levels = {}
    local heading = 1
    local fence_character = nil
    local fence_length = 0
    local fence_level = 0
    local indents = { 0 }
    local content_level = 0

    -- The nesting depth of an indent, whatever width the note uses.
    local function level_of(indent)
        while #indents > 1 and indent < indents[#indents] do
            table.remove(indents)
        end
        if indent > indents[#indents] then
            table.insert(indents, indent)
        end
        return #indents - 1
    end

    for index, line in ipairs(lines) do
        local character, length, after = fence_run(line)

        if fence_character then
            local inside_level = fence_level

            -- A closing fence uses the same character, is at least as long as the
            -- opening one, and has nothing but whitespace after it.
            if character == fence_character and length >= fence_length and after:match("^%s*$") then
                fence_character, fence_length = nil, 0
                fence_level = 0
            end
            levels[index] = tostring(math.min(heading + inside_level, 20))
        elseif character then
            fence_character, fence_length = character, length
            local whitespace = line:match("^%s*") or ""
            content_level = level_of(columns(whitespace))
            fence_level = content_level
            levels[index] = tostring(math.min(heading + fence_level, 20))
        else
            local hashes = line:match("^(#+)%s") or line:match("^(#+)$")
            if hashes and #hashes <= 6 then
                heading = #hashes
                indents = { 0 }
                content_level = 0
                fence_level = 0
                levels[index] = ">" .. heading
            elseif line:match("^%s*$") then
                levels[index] = tostring(math.min(heading + content_level, 20))
            else
                local whitespace = line:match("^%s*") or ""
                content_level = level_of(columns(whitespace))
                levels[index] = tostring(math.min(heading + content_level, 20))
            end
        end
    end

    return levels
end

-- `foldexpr` is evaluated for every line, so cache the computed levels until
-- the buffer changes.
_G[fold_function] = function(lnum)
    local buffer = vim.api.nvim_get_current_buf()
    local tick = vim.api.nvim_buf_get_changedtick(buffer)
    local cache = vim.b.bureau_notes_folds
    if not cache or cache.tick ~= tick then
        cache = { tick = tick, levels = fold_levels(buffer) }
        vim.b.bureau_notes_folds = cache
    end
    return cache.levels[lnum] or "0"
end

local function in_repository(buffer)
    local name = vim.api.nvim_buf_get_name(buffer)
    return name ~= "" and under(name, root)
end

local function apply()
    local buffer = vim.api.nvim_get_current_buf()
    if vim.bo[buffer].filetype ~= "markdown" or not in_repository(buffer) then
        return
    end

    -- Remember the window's own fold settings so leaving a bureau note can put
    -- them back. `root` says which repository currently owns those settings.
    if not vim.w.bureau_notes_saved then
        vim.w.bureau_notes_saved = {
            foldmethod = vim.wo.foldmethod,
            foldexpr = vim.wo.foldexpr,
            foldlevel = vim.wo.foldlevel,
            root = root,
        }
    else
        vim.w.bureau_notes_saved.root = root
    end

    -- Folds are computed from the note itself, not from a plugin.
    vim.wo.foldmethod = "expr"
    vim.wo.foldexpr = "v:lua." .. fold_function .. "(v:lnum)"
    -- Keep every fold open by default; use `zM` to close them all, `zo`/`zc` to
    -- open or close one. Set this to 2 to fold `###` subsections and nested
    -- lists as soon as the file opens.
    vim.wo.foldlevel = 99
end

local function restore()
    local buffer = vim.api.nvim_get_current_buf()
    local saved = vim.w.bureau_notes_saved
    if not saved then
        return
    end

    -- Keep the settings for a Markdown buffer in the repository that owns them.
    if vim.bo[buffer].filetype == "markdown" and saved.root then
        local name = vim.api.nvim_buf_get_name(buffer)
        if name ~= "" and under(name, saved.root) then
            return
        end
    end

    vim.wo.foldmethod = saved.foldmethod
    vim.wo.foldexpr = saved.foldexpr
    vim.wo.foldlevel = saved.foldlevel
    vim.w.bureau_notes_saved = nil
end

vim.api.nvim_create_autocmd({ "BufEnter", "FileType" }, {
    group = group,
    callback = function()
        restore()
        apply()
    end,
})

apply()

-------------------------------------------------------------------------------
-- `:Bureau` commands.
--
-- `:Bureau tasks` fills Neovim's quickfix list from `bureau tasks --quickfix`
-- and opens it. `:Bureau doctor` does the same with `bureau doctor`. The
-- `-telescope` variants open the same locations in Telescope without touching
-- the quickfix list. Telescope is optional; those variants warn when it is not
-- installed.
--
-- The tasks variants accept `--all` or `--stale`; `doctor` has no such flag. These commands
-- need Neovim 0.10+ for `vim.system` and `vim.fs.root`.
-------------------------------------------------------------------------------

local function bureau_binary()
    local configured = vim.g.bureau_command
    if type(configured) == "string" and configured ~= "" then
        return configured
    end
    return vim.fn.exepath("bureau")
end

-- The command runs in the current buffer's repository, not in the directory of
-- this file: one Neovim session can source several `.nvim.lua` files.
local function repository_root()
    local found = vim.fs.root(0, ".git")
    if found then
        return found
    end

    local cwd = vim.fn.getcwd()
    local ok, top = pcall(vim.fn.systemlist, { "git", "-C", cwd, "rev-parse", "--show-toplevel" })
    if ok and top[1] and top[1] ~= "" then
        return top[1]
    end
    return nil
end

local function parse_tasks(output, root)
    local entries = {}
    for line in output:gmatch("[^\n]+") do
        line = line:gsub("\r$", "")
        local path, lnum, col, text = line:match("^(.-):(%d+):(%d+): (.*)$")
        if path then
            entries[#entries + 1] = {
                filename = vim.fs.joinpath(root, path),
                lnum = tonumber(lnum),
                col = tonumber(col),
                text = text,
            }
        end
    end
    return entries
end

local function parse_doctor(output, root)
    local entries = {}
    local summary = nil
    for line in output:gmatch("[^\n]+") do
        line = line:gsub("\r$", "")
        local path, lnum, col, severity, message = line:match("^(.-):(%d+):(%d+): (%a+): (.*)$")
        if path and (severity == "Warning" or severity == "Error") then
            entries[#entries + 1] = {
                filename = vim.fs.joinpath(root, path),
                lnum = tonumber(lnum),
                col = tonumber(col),
                text = message,
                type = severity:sub(1, 1),
                severity = severity,
            }
        elseif line ~= "" then
            summary = line
        end
    end
    return entries, summary
end

local function bureau_run(command, flags)
    local binary = bureau_binary()
    if binary == "" then
        vim.notify("bureau: executable not found", vim.log.levels.ERROR)
        return nil
    end

    local root = repository_root()
    if not root then
        vim.notify("bureau: not inside a Git repository", vim.log.levels.ERROR)
        return nil
    end

    local args = { binary, command }
    vim.list_extend(args, flags)

    local ok, result = pcall(vim.system, args, { cwd = root, text = true })
    if not ok then
        vim.notify("bureau: could not run '" .. binary .. "'", vim.log.levels.ERROR)
        return nil
    end

    local waited, completed = pcall(function()
        return result:wait()
    end)
    if not waited then
        vim.notify("bureau: could not run '" .. binary .. "'", vim.log.levels.ERROR)
        return nil
    end

    return completed, root
end

local function bureau_entries(command, flags)
    local completed, root = bureau_run(command, flags)
    if not completed then
        return nil
    end

    local entries, summary
    if command == "tasks" then
        entries = parse_tasks(completed.stdout, root)
    else
        entries, summary = parse_doctor(completed.stdout, root)
    end

    if completed.stderr ~= "" then
        local failed = completed.code ~= 0 and #entries == 0
        vim.notify(completed.stderr, failed and vim.log.levels.ERROR or vim.log.levels.WARN)
    end

    if command == "tasks" then
        if completed.code ~= 0 then
            return nil
        end
        if #entries == 0 then
            vim.notify("bureau tasks: no actionable tasks", vim.log.levels.INFO)
            return nil
        end
        return entries
    end

    -- `bureau doctor` exits 1 when it found errors; that is a successful run
    -- with findings, so only an empty result is a failure.
    if #entries == 0 then
        if completed.code ~= 0 then
            if completed.stderr == "" then
                vim.notify("bureau doctor: failed", vim.log.levels.ERROR)
            end
            return nil
        end
        vim.notify(summary or "bureau doctor: no findings", vim.log.levels.INFO)
        return nil
    end

    return entries
end

local function bureau_quickfix(command, flags)
    local entries = bureau_entries(command, flags)
    if not entries then
        return
    end

    local items = {}
    for _, entry in ipairs(entries) do
        items[#items + 1] = {
            filename = entry.filename,
            lnum = entry.lnum,
            col = entry.col,
            text = entry.text,
            type = entry.type,
        }
    end

    vim.fn.setqflist({}, "r", { items = items, title = "bureau " .. command })
    vim.cmd("copen")
end

local function bureau_telescope(command, flags)
    local ok, telescope = pcall(function()
        return {
            pickers = require("telescope.pickers"),
            finders = require("telescope.finders"),
            previewers = require("telescope.previewers"),
            conf = require("telescope.config").values,
        }
    end)
    if not ok then
        vim.notify("bureau: Telescope is not installed", vim.log.levels.WARN)
        return
    end

    local entries = bureau_entries(command, flags)
    if not entries then
        return
    end

    telescope.pickers
        .new({}, {
            prompt_title = "bureau " .. command,
            finder = telescope.finders.new_table({
                results = entries,
                entry_maker = function(entry)
                    local display = entry.text
                    if entry.severity then
                        display = entry.severity .. ": " .. display
                    end
                    return {
                        value = entry,
                        display = display,
                        ordinal = entry.filename .. " " .. display,
                        filename = entry.filename,
                        lnum = entry.lnum,
                        col = entry.col,
                    }
                end,
            }),
            previewer = telescope.previewers.vimgrep.new({}),
            sorter = telescope.conf.generic_sorter({}),
        })
        :find()
end

vim.api.nvim_create_user_command("Bureau", function(opts)
    local action, extra = opts.args:match("^(%S+)%s*(.*)$")
    local tasks = action == "tasks" or action == "tasks-telescope"
    local doctor = action == "doctor" or action == "doctor-telescope"
    local telescope = action == "tasks-telescope" or action == "doctor-telescope"

    if not tasks and not doctor then
        vim.notify(
            "bureau: expected tasks, tasks-telescope, doctor or doctor-telescope",
            vim.log.levels.ERROR
        )
        return
    end
    if extra ~= "" and extra ~= "--all" and extra ~= "--stale" then
        vim.notify("bureau: unknown argument '" .. extra .. "'", vim.log.levels.ERROR)
        return
    end
    if extra ~= "" and not tasks then
        vim.notify("bureau: " .. extra .. " is only supported for tasks", vim.log.levels.ERROR)
        return
    end

    local command = tasks and "tasks" or "doctor"
    local flags = {}
    if tasks then
        table.insert(flags, "--quickfix")
        if extra ~= "" then
            table.insert(flags, extra)
        end
    end

    if telescope then
        bureau_telescope(command, flags)
    else
        bureau_quickfix(command, flags)
    end
end, {
    nargs = "+",
    complete = function()
        return { "tasks", "tasks-telescope", "doctor", "doctor-telescope" }
    end,
    desc = "Run bureau tasks or doctor",
    force = true,
})
