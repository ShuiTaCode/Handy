# Spoken commands

Holding Space during a dictation sends the transcript to an OpenAI-compatible model instead of pasting it. Handy talks to that model through [OmniRoute](https://github.com/diegosouzapw/OmniRoute), or any other server that exposes `POST /v1/chat/completions` with tool calls. The default address is OmniRoute's local port, `http://127.0.0.1:20128/v1`.

The address, the model name, and the API key are settings on this computer. The key is stored in the app data file `agent-api-key` and is not part of the repository, the log, or the settings window after it is saved.

`agent-context.md` in the same app data folder is optional. Handy appends it to the agent's instructions. Use it for this computer's project folders and start commands. It is not part of the repository.

The model can only start programs through terminal tools. Each tool opens a Windows Terminal tab, runs the PowerShell command in that tab, and records the session name, command, and process id under `agent-sessions`. A later phrase can list, read, stop, or restart that same session. The chat window shows the exchange and does not own the process.

`agent_enabled` defaults to off.
