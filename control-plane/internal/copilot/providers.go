package copilot

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/netguard"
)

const (
	defaultOpenAIEndpoint    = "https://api.openai.com/v1"
	defaultOpenAIModel       = "gpt-4o-mini"
	defaultGeminiEndpoint    = "https://generativelanguage.googleapis.com"
	defaultGeminiModel       = "gemini-2.5-flash"
	defaultAnthropicEndpoint = "https://api.anthropic.com"
	defaultAnthropicModel    = "claude-sonnet-4-20250514"
	maxLLMResponseBytes      = 2 << 20
)

func defaultEndpointFor(provider string) string {
	switch provider {
	case "gemini":
		return defaultGeminiEndpoint
	case "anthropic":
		return defaultAnthropicEndpoint
	default:
		return defaultOpenAIEndpoint
	}
}

func defaultModelFor(provider string) string {
	switch provider {
	case "gemini":
		return defaultGeminiModel
	case "anthropic":
		return defaultAnthropicModel
	default:
		return defaultOpenAIModel
	}
}

func isValidProvider(p string) bool {
	return p == "openai" || p == "gemini" || p == "anthropic"
}

func callProvider(
	ctx context.Context,
	client *http.Client,
	provider, endpoint, model, apiKey string,
	temperature float64,
	maxTokens int,
	systemPrompt string,
	messages []ChatMessage,
) (string, error) {
	if client == nil {
		client = netguard.SafeHTTPClient(60*time.Second, nil)
	}
	endpoint = strings.TrimRight(strings.TrimSpace(endpoint), "/")
	if endpoint == "" {
		endpoint = defaultEndpointFor(provider)
	}
	if err := netguard.ValidateOutboundURL(endpoint, false); err != nil {
		return "", err
	}
	if model == "" {
		model = defaultModelFor(provider)
	}
	switch provider {
	case "openai":
		return callOpenAI(ctx, client, endpoint, model, apiKey, temperature, maxTokens, systemPrompt, messages)
	case "gemini":
		return callGemini(ctx, client, endpoint, model, apiKey, temperature, maxTokens, systemPrompt, messages)
	case "anthropic":
		return callAnthropic(ctx, client, endpoint, model, apiKey, temperature, maxTokens, systemPrompt, messages)
	default:
		return "", fmt.Errorf("unsupported AI provider %q", provider)
	}
}

func callOpenAI(
	ctx context.Context,
	client *http.Client,
	endpoint, model, apiKey string,
	temperature float64,
	maxTokens int,
	systemPrompt string,
	messages []ChatMessage,
) (string, error) {
	type msg struct {
		Role    string `json:"role"`
		Content string `json:"content"`
	}
	all := make([]msg, 0, len(messages)+1)
	if systemPrompt != "" {
		all = append(all, msg{Role: "system", Content: systemPrompt})
	}
	for _, m := range messages {
		all = append(all, msg{Role: m.Role, Content: m.Content})
	}
	body, err := json.Marshal(map[string]any{
		"model":       model,
		"messages":    all,
		"temperature": temperature,
		"max_tokens":  maxTokens,
	})
	if err != nil {
		return "", err
	}

	target := endpoint
	if !strings.HasSuffix(target, "/chat/completions") {
		target += "/chat/completions"
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/json")
	if apiKey != "" {
		req.Header.Set("Authorization", "Bearer "+apiKey)
	}

	raw, status, err := doJSON(client, req)
	if err != nil {
		return "", err
	}
	if status >= 400 {
		return "", fmt.Errorf("openai-compatible API returned HTTP %d: %s", status, truncateErr(raw))
	}
	var parsed struct {
		Choices []struct {
			Message struct {
				Content string `json:"content"`
			} `json:"message"`
		} `json:"choices"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		return "", fmt.Errorf("decode openai response: %w", err)
	}
	if len(parsed.Choices) == 0 || strings.TrimSpace(parsed.Choices[0].Message.Content) == "" {
		return "", fmt.Errorf("empty response from model %q", model)
	}
	return parsed.Choices[0].Message.Content, nil
}

func callGemini(
	ctx context.Context,
	client *http.Client,
	endpoint, model, apiKey string,
	temperature float64,
	maxTokens int,
	systemPrompt string,
	messages []ChatMessage,
) (string, error) {
	type part struct {
		Text string `json:"text"`
	}
	type content struct {
		Role  string `json:"role,omitempty"`
		Parts []part `json:"parts"`
	}
	contents := make([]content, 0, len(messages))
	for _, m := range messages {
		role := "user"
		if m.Role == "assistant" {
			role = "model"
		}
		contents = append(contents, content{Role: role, Parts: []part{{Text: m.Content}}})
	}
	payload := map[string]any{
		"contents": contents,
		"generationConfig": map[string]any{
			"temperature":     temperature,
			"maxOutputTokens": maxTokens,
		},
	}
	if systemPrompt != "" {
		payload["systemInstruction"] = content{Parts: []part{{Text: systemPrompt}}}
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}

	target := fmt.Sprintf("%s/v1beta/models/%s:generateContent", endpoint, url.PathEscape(model))
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/json")
	if apiKey != "" {
		req.Header.Set("x-goog-api-key", apiKey)
	}

	raw, status, err := doJSON(client, req)
	if err != nil {
		return "", err
	}
	if status >= 400 {
		return "", fmt.Errorf("gemini API returned HTTP %d: %s", status, truncateErr(raw))
	}
	var parsed struct {
		Candidates []struct {
			Content struct {
				Parts []struct {
					Text string `json:"text"`
				} `json:"parts"`
			} `json:"content"`
		} `json:"candidates"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		return "", fmt.Errorf("decode gemini response: %w", err)
	}
	if len(parsed.Candidates) == 0 {
		return "", fmt.Errorf("empty response from gemini model %q", model)
	}
	var sb strings.Builder
	for _, p := range parsed.Candidates[0].Content.Parts {
		sb.WriteString(p.Text)
	}
	if strings.TrimSpace(sb.String()) == "" {
		return "", fmt.Errorf("empty text from gemini model %q", model)
	}
	return sb.String(), nil
}

func callAnthropic(
	ctx context.Context,
	client *http.Client,
	endpoint, model, apiKey string,
	temperature float64,
	maxTokens int,
	systemPrompt string,
	messages []ChatMessage,
) (string, error) {
	type cacheControl struct {
		Type string `json:"type"`
	}
	type textBlock struct {
		Type         string        `json:"type"`
		Text         string        `json:"text"`
		CacheControl *cacheControl `json:"cache_control,omitempty"`
	}
	type msg struct {
		Role    string      `json:"role"`
		Content []textBlock `json:"content"`
	}
	all := make([]msg, 0, len(messages))
	cacheIdx := len(messages) - 2
	for i, m := range messages {
		role := "user"
		if m.Role == "assistant" {
			role = "assistant"
		}
		blk := textBlock{Type: "text", Text: m.Content}
		if i == cacheIdx {
			blk.CacheControl = &cacheControl{Type: "ephemeral"}
		}
		all = append(all, msg{Role: role, Content: []textBlock{blk}})
	}
	payload := map[string]any{
		"model":       model,
		"max_tokens":  maxTokens,
		"temperature": temperature,
		"messages":    all,
	}
	if systemPrompt != "" {
		payload["system"] = []textBlock{{
			Type:         "text",
			Text:         systemPrompt,
			CacheControl: &cacheControl{Type: "ephemeral"},
		}}
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}

	target := endpoint
	if !strings.HasSuffix(target, "/v1/messages") {
		target += "/v1/messages"
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("anthropic-version", "2023-06-01")
	if apiKey != "" {
		req.Header.Set("x-api-key", apiKey)
	}

	raw, status, err := doJSON(client, req)
	if err != nil {
		return "", err
	}
	if status >= 400 {
		return "", fmt.Errorf("anthropic API returned HTTP %d: %s", status, truncateErr(raw))
	}
	var parsed struct {
		Content []struct {
			Type string `json:"type"`
			Text string `json:"text"`
		} `json:"content"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		return "", fmt.Errorf("decode anthropic response: %w", err)
	}
	var sb strings.Builder
	for _, block := range parsed.Content {
		if block.Type == "text" {
			sb.WriteString(block.Text)
		}
	}
	if strings.TrimSpace(sb.String()) == "" {
		return "", fmt.Errorf("empty response from anthropic model %q", model)
	}
	return sb.String(), nil
}

func doJSON(client *http.Client, req *http.Request) ([]byte, int, error) {
	resp, err := client.Do(req)
	if err != nil {
		return nil, 0, err
	}
	defer func() { _ = resp.Body.Close() }()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxLLMResponseBytes))
	if err != nil {
		return nil, resp.StatusCode, err
	}
	return raw, resp.StatusCode, nil
}

func truncateErr(raw []byte) string {
	s := strings.TrimSpace(string(raw))
	if len(s) > 320 {
		return s[:320] + "…"
	}
	return s
}
