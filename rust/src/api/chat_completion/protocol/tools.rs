use serde_json::{json, Value};

use crate::api::provider_config::ApiProtocol;

/// Which native tools are exposed to the model for a completion attempt.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::api::chat_completion) enum ToolSet {
    #[default]
    None,
    #[cfg_attr(not(test), allow(dead_code))]
    WebOnly,
    MemoryOnly,
    GroupMemoryOnly,
    WebAndMemory,
    WebAndGroupMemory,
}

impl ToolSet {
    #[flutter_rust_bridge::frb(ignore)]
    pub(in crate::api::chat_completion) fn allows_memory(self) -> bool {
        self.memory_only() != Self::None
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(in crate::api::chat_completion) fn memory_only(self) -> Self {
        match self {
            Self::MemoryOnly | Self::WebAndMemory => Self::MemoryOnly,
            Self::GroupMemoryOnly | Self::WebAndGroupMemory => Self::GroupMemoryOnly,
            Self::None | Self::WebOnly => Self::None,
        }
    }
}

/// Controls whether exposed tools may be invoked in this turn.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::api::chat_completion) enum ToolChoice {
    #[default]
    Auto,
    /// Keep `tools` definitions intact for cache & schema validity while
    /// preventing further tool invocations on the final synthesis turn.
    None,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::api::chat_completion) struct NativeToolCall {
    pub id: String,
    /// Upstream provider-assigned call ID (if explicitly supplied, e.g. Gemini `functionCall.id`).
    pub provider_id: Option<String>,
    pub name: String,
    pub arguments: Value,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::api::chat_completion) struct ModelTurn {
    pub text: String,
    pub tool_calls: Vec<NativeToolCall>,
    /// Provider-native assistant message preserved verbatim for multi-turn tool replay
    /// (retains Anthropic thinking blocks and Gemini thought signatures).
    pub raw_assistant_turn: Option<Value>,
}

impl ModelTurn {
    #[flutter_rust_bridge::frb(ignore)]
    pub(in crate::api::chat_completion) fn text_only(text: String) -> Self {
        Self {
            text,
            tool_calls: Vec::new(),
            raw_assistant_turn: None,
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(in crate::api::chat_completion) fn has_tool_calls(&self) -> bool {
        !self.tool_calls.is_empty()
    }
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::api::chat_completion) struct ToolResult {
    pub call_id: String,
    pub provider_id: Option<String>,
    pub name: String,
    pub content: String,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::api::chat_completion) struct ToolExchange {
    pub assistant_turn: Value,
    pub results: Vec<ToolResult>,
}

struct ToolSpec {
    name: &'static str,
    description: &'static str,
    parameters: fn() -> Value,
}

fn web_search_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": {
                "type": "string",
                "description": "公开搜索词，禁含隐私/住址/坐标/凭据。"
            },
            "category": {
                "type": "string",
                "enum": ["general", "news", "release", "paper", "meme", "wiki", "weather", "market"],
                "description": "选源类型。"
            },
            "platform": {
                "type": "string",
                "enum": ["bilibili", "x", "douyin", "github", "v2ex", "reddit"],
                "description": "指定平台。"
            },
            "exact_subject": {
                "type": "string",
                "description": "精确匹配词。"
            },
            "refresh": {
                "type": "boolean",
                "description": "重搜/换源。"
            }
        },
        "required": ["query"]
    })
}

fn read_url_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": {
                "type": "string",
                "description": "用户提供的公开 HTTPS 链接。"
            },
            "ref_id": {
                "type": "string",
                "description": "搜索/热榜返回的 web:N。"
            },
            "mode": {
                "type": "string",
                "enum": ["auto", "post", "thread", "comments"],
                "description": "精读模式。"
            },
            "focus": {
                "type": "string",
                "description": "长文焦点词。"
            }
        }
    })
}

fn web_trends_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "source": {
                "type": "string",
                "enum": ["x_trends", "weibo", "zhihu", "bilibili", "douyin", "toutiao", "baidu", "v2ex", "hackernews"],
                "description": "榜单。"
            },
            "region": {
                "type": "string",
                "description": "x_trends 地区 slug。"
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": 25
            }
        },
        "required": ["source"]
    })
}

fn memory_search_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "mode": {
                "type": "string",
                "enum": ["search", "describe"],
                "description": "search 检索；describe 时间线概览。"
            },
            "keyword": {
                "type": "string",
                "description": "本地旧聊关键词。"
            },
            "from_date": {
                "type": "string",
                "description": "起始 YYYY-MM-DD。"
            },
            "to_date": {
                "type": "string",
                "description": "结束 YYYY-MM-DD。"
            },
            "speaker": {
                "type": "string",
                "enum": ["user", "assistant"]
            },
            "around_ref": {
                "type": "string",
                "description": "msg:<conv>:<pos> 展开上下文。"
            },
            "window": {
                "type": "integer",
                "minimum": 1,
                "maximum": 6
            }
        }
    })
}

const WEB_TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "web_search",
        description: "搜公开资料、新闻、版本、论文、新梗、天气、行情与社区。",
        parameters: web_search_params,
    },
    ToolSpec {
        name: "read_url",
        description: "精读用户链接或本轮 ref_id（web:N）。",
        parameters: read_url_params,
    },
    ToolSpec {
        name: "web_trends",
        description: "查实时热榜/趋势。",
        parameters: web_trends_params,
    },
];

const MEMORY_TOOL: ToolSpec = ToolSpec {
    name: "memory_search",
    description: "检索私聊旧原话。",
    parameters: memory_search_params,
};

const GROUP_MEMORY_TOOL: ToolSpec = ToolSpec {
    name: "memory_search",
    description: "检索本群可见旧原话与共享记忆。",
    parameters: memory_search_params,
};

fn specs(set: ToolSet) -> Vec<&'static ToolSpec> {
    match set {
        ToolSet::None => Vec::new(),
        ToolSet::WebOnly => WEB_TOOLS.iter().collect(),
        ToolSet::MemoryOnly => vec![&MEMORY_TOOL],
        ToolSet::GroupMemoryOnly => vec![&GROUP_MEMORY_TOOL],
        ToolSet::WebAndMemory => WEB_TOOLS
            .iter()
            .chain(std::iter::once(&MEMORY_TOOL))
            .collect(),
        ToolSet::WebAndGroupMemory => WEB_TOOLS
            .iter()
            .chain(std::iter::once(&GROUP_MEMORY_TOOL))
            .collect(),
    }
}

pub(super) fn definitions(protocol: ApiProtocol, set: ToolSet) -> Option<Value> {
    let list = specs(set);
    if list.is_empty() {
        return None;
    }
    Some(match protocol {
        ApiProtocol::OpenAiCompatible => Value::Array(
            list.into_iter()
                .map(|spec| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": spec.name,
                            "description": spec.description,
                            "parameters": (spec.parameters)(),
                        }
                    })
                })
                .collect(),
        ),
        ApiProtocol::Anthropic => Value::Array(
            list.into_iter()
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "input_schema": (spec.parameters)(),
                    })
                })
                .collect(),
        ),
        ApiProtocol::Gemini => json!([{
            "functionDeclarations": list
                .into_iter()
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "parameters": (spec.parameters)(),
                    })
                })
                .collect::<Vec<_>>()
        }]),
    })
}

pub(super) fn apply_tool_config(
    protocol: ApiProtocol,
    payload: &mut Value,
    set: ToolSet,
    choice: ToolChoice,
) {
    let Some(defs) = definitions(protocol, set) else {
        return;
    };
    payload["tools"] = defs;
    if choice == ToolChoice::None {
        match protocol {
            ApiProtocol::OpenAiCompatible => {
                payload["tool_choice"] = json!("none");
            }
            ApiProtocol::Anthropic => {
                payload["tool_choice"] = json!({"type": "none"});
            }
            ApiProtocol::Gemini => {
                payload["toolConfig"] = json!({
                    "functionCallingConfig": {
                        "mode": "NONE"
                    }
                });
            }
        }
    }
}

pub(super) fn append_exchanges(
    protocol: ApiProtocol,
    wire: &mut Vec<Value>,
    exchanges: &[ToolExchange],
) {
    for exchange in exchanges {
        wire.push(exchange.assistant_turn.clone());
        match protocol {
            ApiProtocol::OpenAiCompatible => {
                for result in &exchange.results {
                    wire.push(json!({
                        "role": "tool",
                        "tool_call_id": result.call_id,
                        "content": result.content,
                    }));
                }
            }
            ApiProtocol::Anthropic => {
                let blocks: Vec<Value> = exchange
                    .results
                    .iter()
                    .map(|result| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": result.call_id,
                            "content": result.content,
                        })
                    })
                    .collect();
                wire.push(json!({
                    "role": "user",
                    "content": blocks,
                }));
            }
            ApiProtocol::Gemini => {
                let parts: Vec<Value> = exchange
                    .results
                    .iter()
                    .map(|result| {
                        let mut resp = json!({
                            "name": result.name,
                            "response": {
                                "result": result.content,
                            }
                        });
                        if let Some(id) = result.provider_id.as_deref() {
                            resp["id"] = json!(id);
                        }
                        json!({ "functionResponse": resp })
                    })
                    .collect();
                wire.push(json!({
                    "role": "user",
                    "parts": parts,
                }));
            }
        }
    }
}

pub(in crate::api::chat_completion) fn parse_tool_arguments(raw: &Value) -> Value {
    match raw {
        Value::Object(_) => raw.clone(),
        Value::Null => json!({}),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return json!({});
            }
            match serde_json::from_str::<Value>(trimmed) {
                Ok(parsed) if parsed.is_object() => parsed,
                _ => Value::String(trimmed.to_owned()),
            }
        }
        other => other.clone(),
    }
}
