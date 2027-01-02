import type { Groups } from "./FilterList";
/** Every tool of the MCP server by what it works on, those that only change what the window shows last. */
export const tools: Groups = {
  Projects: {
    list_projects:
      "List the open projects with their path, Git branch and whether they are idle, building or running.",
    get_status:
      "Read a project’s run options and what start runs, its open files and its terminal tabs.",
    open_project:
      "Open a solution, a Node.js package, a Go module, a Cargo package, a folder or a Git worktree as a project.",
    close_project: "Close a project, as Remove Project on its row does.",
    list_project_forms:
      "List the kinds of project added from a form, such as a SQL server, with their fields.",
    test_project_form:
      "Try a form’s values without adding the project, such as a server’s connection.",
    create_project: "Add the project a form describes.",
    edit_project: "Change the settings of a project added from a form.",
    wait_for_events:
      "Wait for builds, apps, the debugger, chat threads, saves, branch switches and changes in the live errors instead of polling.",
    get_editor_context:
      "Read the user’s file, caret and selection, the unsaved files and the build and debugger state.",
  },
  "Build & run": {
    build:
      "Build the whole project or what start runs. Returns errors and warnings with file, line and column.",
    get_build_errors: "Read the errors and warnings of the last build.",
    start:
      "Build and run the project, as Ctrl+F5 does, or under the debugger, as F5 does.",
    restart: "Stop what runs, then start it again.",
    stop: "End the build and every started app.",
    set_run_options:
      "Choose what the run menu offers: a startup project or profile, a script, a binary, Debug or Release.",
    find_tests: "List the project’s tests by package, class or file, without running them.",
    run_tests:
      "Run the project’s tests, only some of them, or again the ones that failed, on its machine or on a test machine, one run at a time. The agent that asks is woken with the report.",
    list_test_runs: "List the test runs that wait, run or ended, with how many tests passed and failed.",
    get_test_run: "Read the report of a test run: the tests that failed, with what they printed.",
    stop_test_run: "Stop a test run, or take it out of the queue.",
    choose_test_machine: "Choose the machine the project’s tests run on from now on.",
    delete_test_copy: "Delete the copy of the project a test machine keeps for the next run.",
    choose_test_command: "Choose the command that runs the project’s tests from now on, or add or change one.",
    remove_test_command: "Remove a command added to the project’s test commands.",
    create_startup_configuration:
      "Save a named startup profile for one or more runnable projects of a .NET solution.",
  },
  Debugger: {
    set_breakpoints: "Replace the breakpoints of a file.",
    list_breakpoints: "List the project’s breakpoints.",
    get_debug_state:
      "Read whether an app is running or paused, where and why, with its call stack, locals and watches.",
    continue: "Go on from a pause, until the next one or the end.",
    step: "Step over, into or out of a call.",
    pause: "Pause the running app, as Break All does.",
    evaluate: "Evaluate an expression in a frame of the paused app.",
    add_watch: "Watch an expression. It is saved with the project.",
    remove_watch: "Stop watching an expression.",
    get_watches:
      "Read the watched expressions and their values in a frame of the paused app.",
  },
  Files: {
    list_files: "Read the explorer’s tree with each row’s menu.",
    run_explorer_action:
      "Run an entry of a row’s menu, such as building one project or making it the startup project.",
    search_files:
      "Search the project’s files for text, a whole word or a regular expression.",
    read_file: "Read a file as the editor has it, unsaved changes included.",
    edit_file: "Replace exact text in a file, live in every window.",
    write_file: "Give a file all of its text, creating it if needed.",
    create_file: "Create an empty file and open it.",
    create_folder: "Create a folder.",
    rename: "Rename a file or folder. Open editors and breakpoints follow it.",
    move: "Move a file or folder into another folder.",
    copy_file: "Copy a file into a folder.",
    delete: "Delete a file or folder permanently.",
    save_file: "Save an open file.",
    save_all: "Save every file with unsaved changes.",
    close_file: "Close a file’s tab.",
    reload_file:
      "Read an open file again from disk, dropping its unsaved changes.",
  },
  "Code intelligence": {
    get_diagnostics:
      "Read the errors and warnings the language server finds in the code now, without a build.",
    get_hover:
      "Read the signature, type and documentation of the symbol at a place.",
    get_file_outline: "List the symbols a file declares, with their lines.",
    search_symbols: "Find the project’s symbols by name.",
    go_to_definition:
      "Find where a symbol is defined, decompiled framework source included for C#.",
    go_to_implementation:
      "Find what implements an interface, a class or a member.",
    find_references: "List every place that uses a symbol.",
    get_symbol: "Read one whole declaration by its name.",
    edit_symbol:
      "Replace or delete a declaration by its name, or insert text before or after it.",
    rename_symbol: "Rename a symbol in every file that uses it.",
    get_code_actions:
      "List the quick fixes and refactorings the language server offers at a place.",
    apply_code_action: "Apply one of those quick fixes or refactorings.",
  },
  Git: {
    get_git_changes: "List the changed files, or those that differ from a branch or between two commits, optionally with their diffs.",
    revert_git_changes:
      "Undo the changes of some files. New files are deleted.",
    list_branches: "List the local branches and the worktrees.",
    switch_branch: "Switch the project to another branch.",
    list_worktrees: "List the Git worktrees of the project’s repository.",
    switch_worktree:
      "Replace a project with its counterpart in another worktree.",
  },
  Terminals: {
    list_terminals:
      "List every tab of the bottom panel with its stable ID and whether it takes input.",
    get_terminal_output:
      "Read the text of a tab: an app’s console, the build or a shell.",
    open_terminal: "Open a new shell.",
    close_terminal: "Close a terminal and end its processes.",
    execute_terminal_command: "Submit a command to a live terminal.",
    send_terminal_input: "Send text or control characters to a live terminal.",
    paste_terminal_image:
      "Paste an image into a terminal: it is saved as a file there and its path is pasted.",
    rename_terminal: "Rename a terminal’s tab.",
    get_terminal_selection: "Read what the user selected in a terminal.",
  },
  "Coding agents": {
    list_chat_threads: "List the chat threads of a project or of a Lead, and what those at rest wait for.",
    list_thread_workspaces:
      "List where a new thread can work: the project’s own files or a worktree of its own.",
    send_chat_message:
      "Send a coding agent a message, in the latest thread, a given one, a side thread of it or a new one, and be woken when it is done.",
    get_chat_thread:
      "Read how a thread stands, its latest reply and its transcript, waiting until the agent is done if asked.",
    report_result:
      "Say what came of a task: outcome, summary, commits, checks and what is left open.",
    stop_background_task: "Stop one thing a thread’s agent left running in the background.",
    stop_chat: "Stop what a thread’s agent, and the threads it started, are doing.",
    close_chat_thread:
      "Close a thread with its agent, the threads it started and what runs in its own worktree, saying what still runs first.",
    set_chat_thread:
      "Rename a thread, or change its agent, model, effort, permission mode or workspace.",
    list_chat_models: "List the models and reasoning efforts an agent offers.",
    answer_chat_request:
      "Answer an approval, a question or a plan an agent waits on.",
    manage_chat_queue: "Remove, move or send now a queued message.",
    retry_chat_turn: "Send what was asked in a failed turn again.",
    get_chat_agent_info:
      "Read the agent’s own report of its context, its usage or its status.",
    reset_chat_agent_limits:
      "Use an early reset of an agent’s plan limits, when the user asks.",
    get_agent_instructions: "Read the user’s suggestions for agents.",
    get_project_memory: "Read the notes the agents of a project share.",
    save_project_memory: "Keep a note for the project’s other agents.",
    delete_project_memory: "Forget a note of the project’s memory.",
    get_phone_notifications:
      "Say whether and where the user’s phone hears of waiting agents.",
    set_phone_notifications:
      "Turn on or off that the user’s phone hears when an agent waits.",
    publish_artifact:
      "Show the user a web page the agent made, reloaded with each new version.",
    list_artifacts: "List the pages a thread’s agent published.",
    get_artifact: "Read one of those pages.",
  },
  "SQL databases": {
    get_tree:
      "Read a server’s databases, tables, views, procedures, functions, columns, keys and indexes.",
    refresh_tree: "Read a part of that tree from the server again.",
    run_tree_action:
      "Run an entry of an item’s menu, such as Select Top 1000, Edit Top 200, Design or Script as.",
    open_query: "Open a query tab.",
    run_query: "Run SQL and read its results.",
    cancel_query: "Stop the query that runs.",
    list_query_contexts: "List the databases a query can run in.",
    set_query_context: "Choose the database a query runs in.",
    get_query: "Read an open query’s text, its results and whether it runs.",
    set_query_text: "Replace the text of an open query.",
    close_query: "Close an open query.",
    get_query_completions:
      "Read what a query’s autocomplete offers at a place.",
    list_views:
      "List the open grids and texts: results, a table’s rows and its design.",
    get_view: "Read the columns and rows of a grid.",
    edit_view: "Edit a table’s rows or design, as typing in the grid does.",
    get_view_changes: "Read the statements that would apply those edits.",
    apply_view_changes: "Apply those edits in one transaction, all or none.",
    refresh_view: "Read a grid from the database again.",
    close_view: "Close a grid.",
    export_view: "Write a grid as CSV, JSON or text.",
  },
  "Other machines": {
    add_machine: "Add another machine’s code-code over SSH.",
    edit_machine: "Change where a machine is reached.",
    list_machines:
      "List the machines added, how busy each one and this one is, and the computers and phones connected to this one.",
    remove_machine: "Remove a machine. What runs there goes on.",
    remove_parent: "Have a machine or phone connected to this one drop it from its list.",
    block_parent: "Block the connection of a machine or phone to this one.",
    unblock_parent: "Let a machine or phone whose connection is blocked connect again.",
    set_test_machine: "Have a machine run the tests of those that reach it, or no longer.",
    list_remote_directory:
      "List the folders, and the files that open as projects, in a folder of a machine.",
    create_remote_folder: "Create a folder on a machine.",
    open_remote_project: "Open a project on a machine and show it here.",
  },
  "UI tools": {
    open_file: "Show a file at a line and column.",
    navigate_back: "Go back in a project’s editor history.",
    navigate_forward: "Go forward in a project’s editor history.",
    reveal_in_explorer: "Select a file in the explorer.",
    open_test: "Show a test’s details: where it failed and what it printed.",
    open_test_output: "Show what a test run prints, while it goes on and after.",
    move_file_tab: "Move a file’s tab.",
    set_file_view: "Show a Markdown or SVG file as its source or rendered.",
    select_view: "Show a grid’s tab.",
    select_terminal: "Show a terminal’s tab.",
    move_terminal: "Move a terminal’s tab.",
    select_terminal_text: "Select lines of a terminal’s output.",
    set_bottom_panel_visibility: "Show or hide the terminal panel.",
    set_editor_area_visibility:
      "Show or hide the editor area: the open files and the terminals.",
    set_lead_panel_visibility: "Show or hide the Lead panel.",
    set_projects_panel_visibility: "Show or hide the Projects panel.",
    set_right_panel_visibility: "Show or hide the right panel.",
    select_right_panel_tab:
      "Show Solution Explorer, Search, Changes or Tests in the right panel.",
    set_changes_layout: "Lay out the changed files as a tree or as a list.",
    set_projects_view:
      "Search the Projects panel and expand or collapse its machines.",
    move_project: "Move a project in the Projects panel.",
    show_lead:
      "Show the Lead of this machine or of another one, with its projects.",
    disconnect_machine:
      "End the window’s connection to a machine, until you turn to it again.",
    show_chat: "Show a project’s chat at one of its threads, or hide it.",
    open_in_browser: "Show an HTML file in this computer’s browser.",
    open_agent_instructions:
      "Show the file with the user’s suggestions for agents in a tab.",
    open_project_memory: "Show the notes a project’s agents share in a tab.",
  },
};
