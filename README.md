# MiRMiR

MiRMiR is a native LLM runtime, interactive dashboard, and
OpenAI-compatible server for Apple Metal and NVIDIA CUDA. It runs local models,
Hugging Face checkpoints and llama.cpp's GGUF files alike, without Python,
PyTorch, or Transformers in the request path.

MiRMiR is built on [libmir](https://github.com/mirmir-tech/libmir), the native
Rust inference library that provides model loading, generation, scheduling,
K/V cache management, and hardware backend integration.

Use MiRMiR when you want one binary to download and manage models, serve
applications, chat locally, and observe inference performance directly on your
own hardware.

## Three views of the same runtime

### Terminal dashboard

![MiRMiR terminal dashboard](https://mirmir.tech/assets/screenshots/tui-dashboard-0.4.0-a576d174.png)

The TUI brings model management, chat, configuration, request activity, memory,
latency, throughput, and K/V cache telemetry into the terminal.

### Web dashboard

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://mirmir.tech/assets/screenshots/web-dashboard-0.4.0.png">
  <img alt="MiRMiR web dashboard" src="https://mirmir.tech/assets/screenshots/web-dashboard-light.png">
</picture>

The optional web dashboard exposes the same local runtime, models, settings,
and telemetry in a browser.

### MiRMiR for Mac

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://mirmir.tech/assets/screenshots/mac-overview-0.6.0-dark-f6ea7fb4.webp">
  <img alt="MiRMiR for Mac overview with live throughput, time to first token, memory and recent generations" src="https://mirmir.tech/assets/screenshots/mac-overview-0.6.0-light-6bf06191.webp">
</picture>

[MiRMiR for Mac](https://github.com/mirmir-tech/mirmir-app) is a native SwiftUI
app in the menu bar for macOS 26.2 or later on Apple silicon. It includes the
runtime and runs it sandboxed as its own server, separate from the CLI's (its
API is on port 18080), and switches
between this Mac and remote servers over TLS. See the
[Mac app guide](https://docs.mirmir.tech/user/mac-app.html).

## Install

```sh
cargo install mirmir
mirmir
```

The current native backends require Apple Silicon with Metal and MLX, or Linux
with a supported NVIDIA GPU and CUDA toolkit. See the
[installation guide](https://docs.mirmir.tech/getting-started/install.html) for
platform preparation.

Load a GGUF file by its path, or download one quantization of a GGUF
repository from the Hub:

```sh
mirmir model load ~/models/Qwen3-30B-A3B-Q4_K_M.gguf
mirmir model pull unsloth/Qwen3-8B-GGUF:Q4_K_M
```

Its blocks run in place in their GGML types, from the legacy Q4/Q5/Q8 and
K-quants to IQ1–IQ4, MXFP4 and NVFP4; a pull without a variant takes `Q8_0`
when it fits, else `Q4_K_M`. See
[model compatibility](https://docs.mirmir.tech/reference/model-compatibility.html).

Run the server without the dashboard:

```sh
mirmir serve
```

For a service running under a separate account, operators can attach with
`mirmir --system` or `mirmir --socket /path/to/runtime.sock`. These clients never
start a replacement runtime or fall back to personal configuration. See the
[system instance guide](docs/system-instance.md) for group access, systemd setup,
and staging acceptance tests.

Other computers can use a server over TLS with scoped API keys:

```sh
mirmir remote enable                      # on the server: prints a key and fingerprint
mirmir --remote server.local --remote-fingerprint 'AB:CD:…' status
```

See [remote access](docs/remote-access.md) for scopes, certificates and limits.

## What it provides

- local Hugging Face model discovery, download, inspection, and lifecycle,
  for SafeTensors and MLX checkpoints and GGUF files, one quantization of a
  GGUF repository at a time;
- terminal and browser dashboards backed by the same runtime;
- streamed text and vision generation;
- OpenAI-compatible HTTP and SSE endpoints;
- private gRPC control over a Unix socket, and remotely over TLS with scoped
  API keys;
- concurrent scheduling, paged K/V cache, and prefix reuse;
- live latency, throughput, memory, cache, and request telemetry;
- native Metal and CUDA execution through `libmir`.

## HTTP reasoning control

`POST /v1/chat/completions` accepts the Mirmir extension `reasoning`:
`"model_default"` (also the omitted default), `"enabled"`, or `"disabled"`.
It selects the thinking switch for that text request without changing other
requests. For example, a Qwen request can include:

```json
{"model":"/path/to/qwen", "messages":[{"role":"user","content":"Return 2+2."}], "reasoning":"disabled", "max_completion_tokens":256, "stream":true}
```

Explicit modes require a model Jinja template using `enable_thinking` or a
supported built-in Qwen/Gemma template. Other templates, including GPT-OSS
Harmony without this switch, and image requests reject explicit modes.
`model_default` preserves existing rendering, including Qwen thinking.

`max_completion_tokens` and `max_tokens` are aliases for one total budget
covering both reasoning and final content; when both are present they must
agree. Reaching that budget does not guarantee a final answer.
Non-null `reasoning_budget` and `reasoning_effort` are rejected as unsupported.
This HTTP extension is not exposed through the CLI or private gRPC protocol.

## HTTP tool schema constraints

`POST /v1/chat/completions` accepts `"tool_constraints":"schema"` to constrain
native Metal or CUDA decoding to the named tool's parameter schema. Omission or `"none"`
preserves ordinary decoding. Use a named `tool_choice`,
`repetition_penalty: 1`, `min_tokens: 0`, and `ignore_eos: false` (the latter
three can be omitted when the model defaults match). Other combinations return
HTTP 400 instead of silently ignoring the constraint.

Reasoning can be disabled or enabled for Qwen-style prompts with an atomic
`</think>` marker, and for Gemma 4, which may open its own `<|channel>thought`
block. Enabled reasoning stays unconstrained until the closing marker;
then the named tool envelope and arguments are schema-constrained. The existing
request-scoped reasoning-cycle exit policy requires three consecutive repeated
token cycles. Repeating a source quotation elsewhere in reasoning does not force
an exit. The policy cannot modify tokens once the tool grammar is active. The completion
limit still counts reasoning and tool tokens together, and exhaustion before a
complete tool remains HTTP 422. Optional `thinking_token_budget` reserves part of
an explicit `max_tokens` / `max_completion_tokens` limit for the final tool call.
It requires enabled reasoning, text input, schema mode and a native atomic
reasoning delimiter. The positive integer cap must leave at least two tokens
within the total; callers should reserve enough space for their actual schema.
At the cap, only the reasoning delimiter is allowed, then the tool grammar takes
over. Plain chat, image input, disabled/default reasoning and unsupported
`reasoning_budget` / `reasoning_effort` options are rejected. When enabled reasoning,
schema-constrained text tools and an explicit completion limit of at least three
tokens are selected, omitting `thinking_token_budget` reserves one quarter of that
limit (at least two tokens) for the delimiter and tool output. Explicit allowances
override this default; other decoding modes retain their existing behavior.
Neither an explicit nor a derived allowance increases the total completion limit.
This reservation helps avoid reasoning exhausting the entire response, but a large
tool result can still exceed its remaining budget and return HTTP 422.

The supported envelopes are Qwen-style XML tool arguments and Gemma 4's
`<|tool_call>call:name{…}<tool_call|>`. XML values are JSON, including quoted
strings. Gemma 4 keys are bare and sorted as its template renders them; strings
sit between `<|"|>` tokens, while numbers, booleans, `null` and strings with a
`pattern` or `format` are JSON. Nested JSON schemas control types, required
fields, enums and array cardinality. Parameter order is canonical. Root schemas must
be objects with declared properties; unsupported root keywords or compiler
warnings return HTTP 400. Schemas are limited to 64 top-level properties and
512 KB. This does not verify that extracted facts are supported by a source.
The original full schema is validated before returning completed calls.
`uniqueItems` is enforced at this final check, rather than by the token mask;
a duplicate produces HTTP 422. Schema reference retrieval over HTTP and files
is disabled. A token budget that truncates a tool call still returns the existing HTTP 422
invalid-output error. Schema mode runs on Metal and CUDA and is not exposed
through the CLI or private gRPC protocol.

## Structured JSON content

`POST /v1/chat/completions` accepts `response_format` with `text`, `json_object`,
or `json_schema`. A JSON schema needs a nonblank name and `strict: true` (or
omitted). Metal and CUDA constrain decoding and validate the completed JSON.
Literal protocol markers inside strings remain content, not reasoning controls.

JSON content cannot be combined with `tool_constraints: "schema"` or a
required/named `tool_choice`; these combinations return HTTP 400 before work
starts. Sampling requires `repetition_penalty: 1`, `min_tokens: 0`, and
`ignore_eos: false`. Incomplete or invalid final JSON returns
`422 invalid_model_output`; streaming clients must handle errors after partial
content. `thinking_token_budget` and the automatic quarter-budget reservation
also apply to JSON with enabled reasoning. See the
[structured-output guide](https://docs.mirmir.tech/api/structured-output.html).

Templates declaring the controls also accept
`chat_template_kwargs.medium_effort` and `truncate_history_thinking`, in
addition to `enable_thinking`. These are validated per template; the separate
OpenAI `reasoning_effort` field remains unsupported.

JSON response schemas and explicit incompatible sampling settings are rejected
before generation or SSE starts. When sampling controls are omitted in schema
mode, repetition penalty is 1, minimum tokens is 0, and EOS is honored, even if
the checkpoint has different defaults. Valid schemas continue to constrain token
selection during decode; completed content is also checked against the original
schema. Model-specific tokenizer/backend failures can still occur during setup.

## Nemotron-H and speculative decoding

The Nemotron-3.5-Super NVFP4 text path runs on CUDA. MTP is opt-in:

```sh
mirmir config set runtime.speculative_draft_tokens 3
```

The CUDA draft window is bounded to 1–8 tokens; each draft retains rollback state.
This setting does not add speculative memory reservations on CPU or Metal.

Restart the runtime to apply it; use `auto` to remove the override. MTP needs
checkpoint prediction weights and additional memory. It can improve a single
stream, but is not guaranteed to improve a concurrent batch. Nemotron-H's
state-space mixer is not implemented on Metal. Gemma 4 CUDA also gains faster
sliding-window and 512-wide global attention prefill.

A model's TOML file supports `[runtime] kv_blocks = 512` to override global
K/V sizing, useful for a small reranker beside a larger generation model.
Reload that model to apply the override.

## Laya decisions (manual testing)

`POST /v1/decide` asks a local Laya decision checkpoint one question per
property of a flat JSON schema. It is a manual-testing endpoint, separate from
the managed chat models: it uses the server's bearer token, and loads the
checkpoint named in the request on its own worker thread.

```sh
curl -s http://127.0.0.1:8080/v1/decide -H "Authorization: Bearer $KEY" \
  -H 'Content-Type: application/json' -d '{
    "checkpoint": "/models/laya-multilingual",
    "backend": "cpu",
    "state": {"text": "We were billed twice for March."},
    "schema": {"type": "object", "properties": {
      "refund": {"type": "boolean"},
      "urgency": {"type": "integer", "minimum": 1, "maximum": 3}
    }}
  }'
```

`state` is `{"text": ...}` or `{"conversation": [turns]}`; `backend` is `cpu`
(default) or, on macOS, `metal`. The response holds `values` (the decided
schema object) and `fields` with each field's `options`, `probabilities`,
`confidence`, `concentration` and, for scales, `expected_level`. Schemas outside
libmir's supported decision subset (for example `multipleOf`, free strings, or
scales of more than ten levels), unknown backends, and unreadable checkpoints
return HTTP 400.

At most one checkpoint stays loaded; a request for another checkpoint or
backend unloads it first, but only after the new checkpoint has been inspected
successfully, so an unreadable path leaves the resident model in place. Four
requests may wait behind the running one; more return HTTP 503. When a
request's handler is dropped (the server request timeout fires, or the server
notices that the client disconnected), its queued job is skipped before it
loads or runs anything; a decision already running completes and its result is
dropped. Worker tests and a real HTTP timeout regression verify that queued abandoned
work is skipped before a later live request. A live HTTP disconnect is not
yet covered by that regression.
On shutdown the worker finishes the running decision and exits.

## Cached refill latency policy

The default scheduling policy is unchanged. To opt into earlier admission of
one short cached continuation during resident decode, set:

```sh
mirmir config set runtime.cached_prefill_policy interleave_one_block
```

The setting applies when the runtime starts. Restore the backend default with
`mirmir config set runtime.cached_prefill_policy auto`. The explicit default
value is `backend_default`.

This mode trades resident decode latency for earlier refill output. In the
bounded Qwen diagnostic, refill first-token latency fell from about 1 s to
47 ms, while survivor decode took about 22% longer. It did not pass the gate
for default promotion. Admission requires a free slot, a cached queue head,
and at most one KV block of estimated work; actual replay is bounded per step.

## 8-bit output head

Checkpoints that ship a 16-bit output projection (`lm_head`) read it whole on
every decode step; for large vocabularies it is one of the biggest matrices of
the model. To run it in 8 bits instead, set:

```sh
mirmir config set runtime.output_head 8bit
```

The setting applies when a model loads. Restore the checkpoint's own head with
`mirmir config set runtime.output_head auto`. The explicit default value is
`checkpoint`. The 8-bit head changes logits slightly against the published
release, so it stays opt-in. It raised Qwen3.6-35B-A3B-FP8 decode from 56 to
63.5 tok/s on GB10 and from 55 to 66 tok/s on an M5 Pro. CUDA keeps the 16-bit
head too, for prompts of more than eight rows; Metal drops it.

## Short prompts joining CUDA prefill

Dense mixed-attention CUDA models process admitted prompts in completion order.
An idle queue containing only prompts of at most 128 tokens uses a quiet window
capped at 3 ms, while long or mixed queues retain the configured wait.

To let new short queue-head requests join a running long prefill:

```sh
mirmir config set runtime.prefill_refill_policy short_prompt
```

The default is `closed`; `auto` removes the override. Restart the runtime after
changing it. `short_prompt` requires a compatible CUDA model and cannot be
combined with `runtime.prefill_decode_policy = "complete_cohort"`. Admission
respects available request slots, resident KV pages and half the step's token
budget, without overtaking an older long queued prompt. It reduces short-request
waiting but can increase the long request's time to first token.

## Metal decode page reservation

On macOS, optionally reserve available K/V pages against each request's generation
budget:

```sh
mirmir config set runtime.metal_decode_reservation generation_budget
```

The setting takes effect when the runtime starts; restart a running server after
changing it. CLI, TUI and server configuration use the same setting. Unwritten
reserved pages can be reclaimed under pressure. This does not set the output-token
limit; the request still supplies that limit.

The default remains `one_page`. Restore the backend default with:

```sh
mirmir config set runtime.metal_decode_reservation auto
```

Use `one_page` to select that policy explicitly. `auto` removes the override from
`config.toml`. This option remains opt-in: isolated decode gains have not yet
qualified whole-request prefill protection. Other platforms reject this Metal-only
setting instead of silently ignoring it.

## Performance

We are actively improving performance with the goal of catching up to and then
outperforming established inference engines, including
[vLLM](https://github.com/vllm-project/vllm) and
[MLX-LM](https://github.com/ml-explore/mlx-lm). See the
[libmir benchmark index](https://github.com/mirmir-tech/libmir/blob/main/benchmarks/index.md)
for current, reproducible comparisons on CUDA and Apple Silicon.

## Links

- [Documentation](https://docs.mirmir.tech/)
- [crates.io](https://crates.io/crates/mirmir)
- [Rust API documentation](https://docs.rs/mirmir)
- [Source and issues](https://github.com/mirmir-tech/mirmir)

Licensed under Apache-2.0.
