use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiEvidenceKind {
    Generator,
    Prompt,
    Model,
    Workflow,
    SamplingParameters,
    ContentCredentials,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiEvidence {
    pub kind: AiEvidenceKind,
    pub label: String,
    pub confidence: EvidenceConfidence,
    pub source_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceConfidence {
    Explicit,
    Strong,
    Possible,
}

/// Reports metadata signatures only. It does not classify images as AI-generated
/// from visual appearance.
pub fn classify(key: &str, value: &str) -> Vec<AiEvidence> {
    let k = normalize(key);
    let v = normalize(value);
    let mut found = Vec::new();

    if contains_any(&k, &["c2pa", "jumbf", "content credentials", "content_credentials"])
        || contains_any(&v, &["c2pa", "jumbf", "content credentials"])
    {
        found.push(evidence(AiEvidenceKind::ContentCredentials, "Content Credentials / C2PA", EvidenceConfidence::Explicit, key));
    }

    let generators = [
        "stable diffusion", "automatic1111", "a1111", "comfyui", "fooocus",
        "invokeai", "midjourney", "dall-e", "dalle", "adobe firefly",
        "firefly", "leonardo.ai", "ideogram", "novelai", "krita ai",
        "diffusionbee", "draw things", "recraft", "flux.1", "black forest labs",
        "google imagen", "imagen", "gemini", "sora", "runway", "pika",
        "luma dream machine", "kling", "hailuo", "nightcafe", "playground ai",
        "canva magic media", "dreamstudio", "artbreeder", "fotor ai", "pixlr ai",
    ];
    if contains_any(&k, &["software", "creatortool", "creator tool", "generator", "generating software"])
        && contains_any(&v, &generators)
    {
        found.push(evidence(AiEvidenceKind::Generator, "AI generator identifier", EvidenceConfidence::Explicit, key));
    }

    if contains_any(&k, &["prompt", "negativeprompt", "negative prompt", "textprompt", "text prompt"])
        || (k == "parameters" && contains_any(&v, &["steps:", "sampler:", "cfg scale:", "model hash:", "seed:"]))
    {
        found.push(evidence(AiEvidenceKind::Prompt, "Generation prompt", EvidenceConfidence::Strong, key));
    }

    if contains_any(&k, &["model", "modelname", "model hash", "checkpoint", "lora", "vae"])
        && (contains_any(&v, &["safetensors", "checkpoint", "diffusion", "flux", "sdxl", "sd1", "sd2", "pony", "lora", "dreamshaper", "juggernaut", "realvis", "anything v"])
            || k.contains("model hash"))
    {
        found.push(evidence(AiEvidenceKind::Model, "Generation model reference", EvidenceConfidence::Strong, key));
    }

    if contains_any(&k, &["workflow", "comfy", "nodegraph", "graphdata"])
        || (k == "software" && contains_any(&v, &["comfyui", "automatic1111", "invokeai", "fooocus"]))
    {
        found.push(evidence(AiEvidenceKind::Workflow, "Generation workflow", EvidenceConfidence::Strong, key));
    }

    if contains_any(&k, &["sampler", "cfgscale", "cfg scale", "steps", "seed", "scheduler"])
        && !found.iter().any(|e| e.kind == AiEvidenceKind::Prompt)
    {
        found.push(evidence(AiEvidenceKind::SamplingParameters, "Generation parameters", EvidenceConfidence::Possible, key));
    }

    found
}

fn evidence(kind: AiEvidenceKind, label: &'static str, confidence: EvidenceConfidence, key: &str) -> AiEvidence {
    AiEvidence { kind, label: label.to_string(), confidence, source_key: key.to_string() }
}

fn normalize(value: &str) -> String {
    value.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(&normalize(needle)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_stable_diffusion_generation_details() {
        assert!(classify("Software", "Stable Diffusion WebUI").iter().any(|e| e.kind == AiEvidenceKind::Generator));
        assert!(classify("parameters", "steps: 30, sampler: Euler, cfg scale: 7, seed: 11").iter().any(|e| e.kind == AiEvidenceKind::Prompt));
        assert!(classify("Model", "sdxl_base.safetensors").iter().any(|e| e.kind == AiEvidenceKind::Model));
    }

    #[test]
    fn identifies_comfy_workflow() {
        assert!(classify("CreatorTool", "ComfyUI").iter().any(|e| e.kind == AiEvidenceKind::Generator));
        assert!(classify("workflow", "{ nodes: [], links: [] }").iter().any(|e| e.kind == AiEvidenceKind::Workflow));
    }

    #[test]
    fn identifies_content_credentials_separately() {
        assert!(classify("C2PA manifest", "JUMBF Content Credentials").iter().any(|e| e.kind == AiEvidenceKind::ContentCredentials));
    }

    #[test]
    fn does_not_infer_ai_creation_from_generic_comment_text() {
        assert!(classify("ImageDescription", "a beautiful portrait").is_empty());
        assert!(classify("Comment", "shot on a cloudy day").is_empty());
    }
}
