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
                "description": "简洁准确的公开搜索关键词。禁止包含私人聊天内容、详细住址、坐标、手机号、账号或凭据。"
            },
            "category": {
                "type": "string",
                "enum": ["general", "news", "release", "paper", "meme", "wiki", "weather"],
                "description": "按主题选源：news 时事新闻，release 软件/模型最新版本或官方发布，paper 学术论文，meme 网络梗/黑话出处，wiki 百科/游戏机制/设定，weather 已知城市或行政区天气，general 其他公开资料。"
            },
            "platform": {
                "type": "string",
                "enum": ["bilibili", "x", "douyin"],
                "description": "仅在用户明确指定或强相关平台时填写。"
            },
            "exact_subject": {
                "type": "string",
                "description": "需要精确匹配的专有名词、作品名或梗原文，可省略。"
            },
            "refresh": {
                "type": "boolean",
                "description": "用户要求重搜、换个来源或首次结果不准时设为 true。"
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
                "description": "用户刚才给出的公开 HTTPS 网页链接。"
            }
        },
        "required": ["url"]
    })
}

fn memory_search_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "mode": {
                "type": "string",
                "enum": ["search", "describe"],
                "description": "search（默认）按词/日期检索；describe 查看时间线跨度、月度分布和主题目录。"
            },
            "keyword": {
                "type": "string",
                "description": "要查的本地历史聊天关键词；仅按日期或 describe 时可留空。"
            },
            "from_date": {
                "type": "string",
                "description": "可选起始日期，格式 YYYY-MM-DD。"
            },
            "to_date": {
                "type": "string",
                "description": "可选结束日期，格式 YYYY-MM-DD。"
            },
            "speaker": {
                "type": "string",
                "enum": ["user", "assistant"],
                "description": "可选按说话人筛选：user 对方，assistant 自己。"
            },
            "around_ref": {
                "type": "string",
                "description": "凭命中坐标 msg:<conv>:<pos> 展开该消息前后的完整对话。"
            },
            "window": {
                "type": "integer",
                "minimum": 1,
                "maximum": 6,
                "description": "around_ref 前后展开的条数，默认 3，最大 6。"
            }
        }
    })
}

const WEB_TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "web_search",
        description: "搜索公开网络资料（新梗、小众作品、游戏机制、最新软件/模型版本、学术论文、时事新闻、已知城市天气）。闲聊或已有把握的常识直接聊，不确定时再调用；首次结果偏题可换词补搜一次。",
        parameters: web_search_params,
    },
    ToolSpec {
        name: "read_url",
        description: "读取用户消息中提供的公开 HTTPS 网页正文摘录。",
        parameters: read_url_params,
    },
];

const MEMORY_TOOL: ToolSpec = ToolSpec {
    name: "memory_search",
    description: "检索与对方过往私聊的本地聊天原话。仅在对方提到确实聊过的旧事且当前上下文缺细节时调用。",
    parameters: memory_search_params,
};

const GROUP_MEMORY_TOOL: ToolSpec = ToolSpec {
    name: "memory_search",
    description: "检索本群聊的可见历史原话、群内记忆和已共享摘要。仅在群里提到旧事且当前上下文缺细节时调用。",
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

pub(super) fn parse_tool_arguments(raw: &Value) -> Value {
    match raw {
        Value::Object(_) => raw.clone(),
        Value::String(text) => serde_json::from_str::<Value>(text.trim())
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})),
        _ => json!({}),
    }
}
