//! The chat models the Setup Wizard can download. Plain data: edit freely.
//!
//! `recommended` marks the default; exactly one entry has it. `min_gpu_gib` is
//! the graphics memory needed for the model plus room for its context (a
//! little under the marketed size, because cards report slightly less).
//! All entries are Apache-2.0 licensed.

use crate::platform::pins::Pin;

use super::chat_models::ChatModel;

pub const CHAT_MODELS: &[ChatModel] = &[
    ChatModel {
        id: "gemma-4-e4b",
        name: "Gemma 4 E4B",
        description: "Small and quick. Works on almost any computer, including without a graphics card.",
        file_name: "gemma-4-E4B_q4_0-it.gguf",
        min_gpu_gib: 0,
        recommended: false,
        pin: Pin {
            version: "4b4a2c1d",
            url: "https://huggingface.co/google/gemma-4-E4B-it-qat-q4_0-gguf/resolve/4b4a2c1d584be7264f87aac328a1bc739ce81b6c/gemma-4-E4B_q4_0-it.gguf",
            sha256: "676c35070db6dbe52f93e9c864ee0fba4eddea94b9c875d9cb10daff453fbaee",
            size: 5154941280,
        },
    },
    ChatModel {
        id: "gemma-4-12b",
        name: "Gemma 4 12B",
        description: "A good balance of quality and speed. For graphics cards with about 12 GB of memory.",
        file_name: "gemma-4-12b-it-qat-q4_0.gguf",
        min_gpu_gib: 10,
        recommended: true,
        pin: Pin {
            version: "29d09777",
            url: "https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf",
            sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
            size: 6975879296,
        },
    },
    ChatModel {
        id: "qwen-3.8-27b-small",
        name: "Qwen 3.8 27B (compact)",
        description: "A larger model squeezed to fit graphics cards with 16 GB of memory. Knows more, but answers more slowly.",
        file_name: "Qwen3.8-27B-UD-IQ3_XXS.gguf",
        min_gpu_gib: 15,
        recommended: false,
        pin: Pin {
            version: "4af51b35",
            url: "https://huggingface.co/unsloth/Qwen3.8-27B-GGUF/resolve/4af51b3542f775b0a8e4b310bfb3f17e01c306c9/Qwen3.8-27B-UD-IQ3_XXS.gguf",
            sha256: "c0b7c3038681ed2e3040456c1dd45f9858b6c2290bed172c70388a94874f3eee",
            size: 10934860704,
        },
    },
    ChatModel {
        id: "qwen-3.8-27b",
        name: "Qwen 3.8 27B",
        description: "The most capable choice. For graphics cards with 24 GB of memory or more.",
        file_name: "Qwen3.8-27B-UD-Q4_K_M.gguf",
        min_gpu_gib: 22,
        recommended: false,
        pin: Pin {
            version: "4af51b35",
            url: "https://huggingface.co/unsloth/Qwen3.8-27B-GGUF/resolve/4af51b3542f775b0a8e4b310bfb3f17e01c306c9/Qwen3.8-27B-UD-Q4_K_M.gguf",
            sha256: "1bce504dfecd84153666928a41d8a66706f0158d3a317bc5196b72819d7dc529",
            size: 16564259744,
        },
    },
];
