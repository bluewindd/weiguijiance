# Phase 7B Edge Agent Task Control

## Entry Points

- GUI mode: normal Tauri startup
- Headless mode: `weiguijiance.exe --edge-agent`

The headless entry point initializes the local SQLite database, starts the local task worker, recovers queued/running tasks, and then enters the center-sync loop.

## Current Loop

Per heartbeat cycle the edge agent does:

1. Load `edge_agent.json`
2. Register when needed
3. Send heartbeat
4. Sync local terminal/running status to center
5. Claim remote tasks when:
   - inside schedule window
   - no local queued/running task exists
6. Insert claimed tasks into local `tasks`
7. Enqueue newly claimed tasks into the existing local worker

## Local To Center Status Mapping

- local `running` -> center `running`
- local `failed` -> center `failed`
- local `canceled` -> center `cancelled`
- local `succeeded` -> center `completed`

Local `queued` is not mirrored because center already set the remote task to `claimed` during claim.

## Phase 7B Scope

This phase only closes:

- task claim
- task ownership
- local execution handoff
- status backfill to center

## Phase 7C Extension

After local task success, the edge agent now posts:

- transcript segments
- violation rows
- `node_id`
- `video_path`
- `normalized_video_path`
- `file_size`
- `file_mtime`

to `POST /api/edge/tasks/{task_id}/result`.

The center overwrite key is:

- `node_id + normalized_video_path + file_size + file_mtime`

So same-version re-upload overwrites, while same-name-different-path does not.

## Phase 7D Extension

The edge agent now collects and reports:

- CPU usage
- memory usage
- NVIDIA GPU usage when `nvidia-smi` is available
- NVIDIA VRAM usage when `nvidia-smi` is available

Claim is refused locally when any of these thresholds are hit:

- CPU `>= 60`
- memory `>= 75`
- GPU `>= 70`
- VRAM `>= 75`

The edge agent also refuses claim when:

- outside schedule window
- local queued/running task already exists
