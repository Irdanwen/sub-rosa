//! The tools agent-lite offers the model on every turn, before the per-turn
//! additions (a project's files, Python, an assistant's references). Kept
//! apart from the loop in `mod.rs` so the loop stays readable.

pub(super) fn tool_definitions(memory_enabled: bool) -> serde_json::Value {
    let mut tools = vec![
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "search_notes",
                "description": "Search the user's local meeting notes and transcripts. Returns matching snippets with note titles and dates.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Short keyword query (2 to 6 words), in the language of the notes."
                        }
                    },
                    "required": ["query"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "Search the public web for current information.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Web search query." }
                    },
                    "required": ["query"]
                }
            }
        }),
    ];
    // The production surface, kept to the same two tools the desktop MCP has.
    // Deliberately no render tool: the phone's agent can describe and prepare a
    // film, and the spending happens where the user sees the figure.
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "bible",
            "description": "The persistent identities of a production: characters, locations, props, the look. A character named here keeps their face and their described traits across every shot, which is what makes separately generated clips look like one film. Actions: list, save (name, kind, traits, id to update), delete (id).",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "delete"] },
                    "id": { "type": "string" },
                    "kind": { "type": "string", "enum": ["character", "location", "prop", "look"] },
                    "name": { "type": "string" },
                    "traits": { "type": "string", "description": "What must not drift between shots." }
                },
                "required": ["action"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "shots",
            "description": "Read one of the user's notes as the shots a film is made of. Actions: plan (what it would take, and whether it can be read at all), build (start reading - it runs in the background and survives the app closing), read (the current state and the shots). Always plan first and tell the user what it will take. Compiling the shots into a film and paying for it happens in the Studio, not here.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["plan", "build", "read"] },
                    "noteId": { "type": "string" }
                },
                "required": ["action", "noteId"]
            }
        }
    }));
    // Workflows, the same tool the desktop MCP has (ADR-0120): read them and
    // propose a new one as a draft. Never a run: the person runs a workflow
    // where they see its price.
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "workflows",
            "description": "The Studio's workflows: graphs of steps (a prompt, an image, a clip, a voice) wired together. Actions: list, read (id), steps (every step type with its inputs and settings; read it before proposing), propose (name, steps [{id, type, label, params}], wires [{source, target, port}], app {fields [{nodeId, param, label}], outputs [nodeId], intro}). A proposal is a new draft the person keeps or discards in the Studio; it never changes one of theirs, and you never run one.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "read", "steps", "propose"] },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "steps": { "type": "array", "items": { "type": "object" } },
                    "wires": { "type": "array", "items": { "type": "object" } },
                    "app": { "type": "object" }
                },
                "required": ["action"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "search_calendar",
            "description": "Look at the user's calendar for a day: what meetings there are, when, and who is invited. Use it when the question is about their schedule, or to find which meeting a note belongs to. It reads the device's calendar and returns only the window you ask for.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Optional words to filter on (a title or an attendee). Leave empty for the whole window."
                    },
                    "days": {
                        "type": "integer",
                        "description": "Days ahead (positive) or back (negative), at most 7. 0 or 1 means today."
                    }
                },
                "required": []
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "places_search",
            "description": "Find real-world places (businesses, offices, restaurants, landmarks) by name or kind, optionally near a point. Returns names, coordinates, addresses and categories. When you answer with these results, embed them as a subrosa:places chat block, copying the JSON fields verbatim.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "What to look for, including the area when known (e.g. 'expert comptable Annemasse')."
                    },
                    "near": {
                        "type": "object",
                        "properties": {
                            "lat": { "type": "number" },
                            "lng": { "type": "number" }
                        },
                        "required": ["lat", "lng"],
                        "description": "Bias results toward this point."
                    }
                },
                "required": ["query"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "fetch_page",
            "description": "Open a web page and read its text. Use it after web_search when the snippets do not actually answer the question: the snippet is a couple of sentences, the page is the source. Also use it when the user gives you a URL.",
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Full URL, normally taken from a web_search result."
                    }
                },
                "required": ["url"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "summarize_note",
            "description": "Read a long recording end to end and write a faithful account of it, with timestamped chapters. Use this for a talk, a lecture, an interview or a podcast, where the value is the argument rather than the decisions. It costs several model calls and takes minutes, so ask the user before starting one, and never start one just to answer a question read_note could answer.",
            "parameters": {
                "type": "object",
                "properties": {
                    "note_id": {
                        "type": "string",
                        "description": "The noteId from a previous search_notes, list_recent_notes or import result."
                    }
                },
                "required": ["note_id"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "import_link",
            "description": "Turn a link into a note: fetch a podcast feed, a podcast episode or a direct audio or video URL, transcribe it, and write a note. Streaming platform pages (YouTube, Spotify, Vimeo and the like) do not work and will say so. The download happens on the user's machine, so say that it is starting rather than promising the result immediately.",
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "A podcast feed URL, a podcast episode URL, or a direct link to an audio or video file."
                    }
                },
                "required": ["url"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "read_note",
            "description": "Read one note in full: its written note and its transcript. Use this after search_notes or list_recent_notes whenever the question is about what a note actually says (summarising it, listing its decisions, quoting it). Search only returns a short window around a keyword.",
            "parameters": {
                "type": "object",
                "properties": {
                    "note_id": {
                        "type": "string",
                        "description": "The noteId from a previous search_notes or list_recent_notes result."
                    }
                },
                "required": ["note_id"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "list_recent_notes",
            "description": "List the user's most recent notes, newest first, with their ids, titles and previews. Use this for questions about a period rather than a keyword (\"what did I do this week\"), or to find a note when you do not know what to search for.",
            "parameters": {
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "description": "How many notes to list, 1 to 30. Defaults to 10."
                    }
                }
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "create_note",
            "description": "Create a new note in the user's notes. Use it when the user asks you to write something down, draft something, or save a summary. Do not use it to answer a question: answer in the conversation.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title, in the user's language." },
                    "content": { "type": "string", "description": "The note body, in markdown." }
                },
                "required": ["content"]
            }
        }
    }));
    tools.push(serde_json::json!({
        "type": "function",
        "function": {
            "name": "append_to_note",
            "description": "Add text to the end of an existing note. Use it when the user asks to add something to a note that already exists.",
            "parameters": {
                "type": "object",
                "properties": {
                    "note_id": { "type": "string", "description": "The noteId to append to." },
                    "content": { "type": "string", "description": "The text to add, in markdown." }
                },
                "required": ["note_id", "content"]
            }
        }
    }));
    // Word, Excel and PowerPoint files, made by the same writers as on the
    // desktop (ADR-0090).
    tools.push(crate::deliverables::tool_definition());
    if memory_enabled {
        tools.push(serde_json::json!({
            "type": "function",
            "function": {
                "name": "remember",
                "description": "Store a durable fact about the user so it is available in every future conversation. Use it when the user explicitly asks you to remember something, or states a lasting preference or constraint. Do not use it for one-off details of the current conversation.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "text": {
                            "type": "string",
                            "description": "The fact, as one self-contained sentence in the user's language."
                        }
                    },
                    "required": ["text"]
                }
            }
        }));
        tools.push(serde_json::json!({
            "type": "function",
            "function": {
                "name": "search_memories",
                "description": "Search durable facts remembered about the user from past conversations (preferences, projects, constraints). The most important facts are already in your context; use this to look up more when the user references something from an earlier conversation.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Short keyword query, in the user's language."
                        }
                    },
                    "required": ["query"]
                }
            }
        }));
        tools.extend(crate::memory::past_chats::tool_definition());
    }
    serde_json::Value::Array(tools)
}

/// The rule every paid media tool states, on both shells (ADR-0173): the
/// desktop SOUL carries it too.
pub(crate) const SPEND_RULE: &str = "Every spend shows its price first and waits for the user's agreement. A request the provider refused cost nothing; never resend it on your own.";

/// The general chat's Carpe Diem media set (ADR-0173): the desktop's tools,
/// as proposals. Nothing here spends: `propose_media` prepares a card the
/// person launches, `quote_media` and `media_balance` only read. A custom
/// assistant keeps its own pair, offered by the loop from its permissions.
pub(crate) fn general_media_tools() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "quote_media",
                "description": format!("Price media work before proposing it; spends nothing. With only kind, lists the models of that kind, cheapest first, each with its price (and, for edit or upscale, the user's latest gallery pictures to use as sources). With a model, the exact price of that request: give text for speech, duration_seconds for music, scale for upscale, the number of images for edit, duration/resolution/aspect_ratio for video. {SPEND_RULE}"),
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["image", "edit", "upscale", "video", "music", "speech"] },
                        "model": { "type": "string" },
                        "text": { "type": "string", "description": "What a voice will read (speech)." },
                        "duration_seconds": { "type": "number" },
                        "scale": { "type": "integer", "minimum": 2, "maximum": 4 },
                        "images": { "type": "integer", "minimum": 1, "maximum": 3 },
                        "duration": { "type": "string" },
                        "resolution": { "type": "string" },
                        "aspect_ratio": { "type": "string" }
                    },
                    "required": ["kind"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "media_balance",
                "description": "The user's Carpe Diem balance in credits (100 credits = 1 US dollar) and the payment rail in use. Read only. Never suggest switching the rail or topping up: that is the user's decision, in Settings.",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "propose_media",
                "description": format!("Prepare a media generation for the user to launch: a card with its price and a Generate button. Nothing runs and nothing is spent until they press it. First call quote_media and use a returned model id. kind edit retouches one gallery picture, or composes two or three into one; upscale enlarges one (scale 2 to 4). Sources are gallery file names, from quote_media's recent_images, never paths or links. speech reads the prompt aloud (voice: one of the model's voices, or the user's own cloned voice as cloned:<id> on the model it was made for). parameters supports: image width/height (256-2048, multiples of 64), seed, aspect_ratio; video duration/resolution/aspect_ratio; music duration_seconds, force_instrumental, lyrics_prompt, lyrics_optimizer, loop; speech voice, speed; edit gallery_files (1 to 3); upscale gallery_files (1), scale. Copy the returned subrosa:media block verbatim into your reply, and never claim the generation has started. {SPEND_RULE}"),
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["image", "edit", "upscale", "video", "music", "speech"] },
                        "model": { "type": "string" },
                        "prompt": { "type": "string" },
                        "parameters": { "type": "object" }
                    },
                    "required": ["kind", "model", "prompt"]
                }
            }
        }),
    ]
}
