package copilot

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

type Service struct {
	repo      *Repository
	secrets   *secretbox.Box
	env       EnvDefaults
	syncSvc   *syncbranch.Service
	configOps *configops.Service
	client    *http.Client
}

func NewService(
	store *db.Store,
	secrets *secretbox.Box,
	env EnvDefaults,
	syncSvc *syncbranch.Service,
	configOps *configops.Service,
) *Service {
	if secrets == nil {
		secrets = secretbox.New("")
	}
	return &Service{
		repo:      NewRepository(store),
		secrets:   secrets,
		env:       env,
		syncSvc:   syncSvc,
		configOps: configOps,
		client:    &http.Client{Timeout: 60 * time.Second},
	}
}

func (s *Service) resolveRuntime(ctx context.Context) (Settings, string, error) {
	stored, err := s.repo.Get(ctx)
	if err != nil {
		return Settings{}, "", errx.Internal("load copilot settings", err)
	}
	if stored != nil {
		plainKey, err := s.secrets.Open(stored.APIKey)
		if err != nil {
			return Settings{}, "", errx.Internal("decrypt copilot api_key", err)
		}
		out := Settings{
			Provider:    stored.Provider,
			Endpoint:    stored.Endpoint,
			Model:       stored.Model,
			HasAPIKey:   plainKey != "",
			Temperature: stored.Temperature,
			MaxTokens:   stored.MaxTokens,
			Enabled:     stored.Enabled,
			Source:      "database",
			UpdatedAt:   stored.UpdatedAt,
		}
		if out.HasAPIKey {
			out.APIKey = secretbox.Mask
		}
		return out, plainKey, nil
	}

	provider := strings.ToLower(strings.TrimSpace(s.env.Provider))
	if provider == "" {
		provider = "openai"
	}
	endpoint := strings.TrimSpace(s.env.Endpoint)
	if endpoint == "" {
		endpoint = defaultEndpointFor(provider)
	}
	model := strings.TrimSpace(s.env.Model)
	if model == "" {
		model = defaultModelFor(provider)
	}
	plainKey := strings.TrimSpace(s.env.APIKey)
	enabled := s.env.Provider != "" || s.env.Endpoint != "" || plainKey != ""
	out := Settings{
		Provider:    provider,
		Endpoint:    endpoint,
		Model:       model,
		HasAPIKey:   plainKey != "",
		Temperature: 0.2,
		MaxTokens:   2048,
		Enabled:     enabled,
		Source:      "env",
	}
	if !enabled {
		out.Source = "unconfigured"
	}
	if out.HasAPIKey {
		out.APIKey = secretbox.Mask
	}
	return out, plainKey, nil
}

func (s *Service) GetSettings(ctx context.Context) (*Settings, error) {
	cfg, _, err := s.resolveRuntime(ctx)
	if err != nil {
		return nil, err
	}
	return &cfg, nil
}

func (s *Service) UpdateSettings(ctx context.Context, req UpdateSettingsRequest) (*Settings, error) {
	provider := strings.ToLower(strings.TrimSpace(req.Provider))
	if !isValidProvider(provider) {
		return nil, errx.Validation("invalid_provider", fmt.Sprintf("provider must be 'openai', 'gemini', or 'anthropic', got %q", req.Provider))
	}
	endpoint := strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")
	if endpoint == "" {
		endpoint = defaultEndpointFor(provider)
	}
	u, err := url.ParseRequestURI(endpoint)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return nil, errx.Validation("invalid_endpoint", "endpoint must be a valid http:// or https:// URL")
	}
	model := strings.TrimSpace(req.Model)
	if model == "" {
		model = defaultModelFor(provider)
	}
	temp := 0.2
	if req.Temperature != nil {
		if *req.Temperature < 0 || *req.Temperature > 2 {
			return nil, errx.Validation("invalid_temperature", "temperature must be between 0.0 and 2.0")
		}
		temp = *req.Temperature
	}
	maxTokens := 2048
	if req.MaxTokens != nil {
		if *req.MaxTokens < 128 || *req.MaxTokens > 16384 {
			return nil, errx.Validation("invalid_max_tokens", "max_tokens must be between 128 and 16384")
		}
		maxTokens = *req.MaxTokens
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	var existingSealed string
	if prev, err := s.repo.Get(ctx); err == nil && prev != nil {
		existingSealed = prev.APIKey
	}
	sealedKey, err := s.secrets.SealString(strings.TrimSpace(req.APIKey), existingSealed)
	if err != nil {
		return nil, errx.Internal("seal copilot api_key", err)
	}

	if err := s.repo.Upsert(ctx, storedSettings{
		Provider:    provider,
		Endpoint:    endpoint,
		Model:       model,
		APIKey:      sealedKey,
		Temperature: temp,
		MaxTokens:   maxTokens,
		Enabled:     enabled,
	}); err != nil {
		return nil, errx.Internal("save copilot settings", err)
	}
	return s.GetSettings(ctx)
}

func (s *Service) TestConnection(ctx context.Context) (*TestResult, error) {
	cfg, plainKey, err := s.resolveRuntime(ctx)
	if err != nil {
		return nil, err
	}
	start := time.Now()
	reply, callErr := callProvider(
		ctx, s.client,
		cfg.Provider, cfg.Endpoint, cfg.Model, plainKey,
		0.0, 32,
		"Reply with OK only.",
		[]ChatMessage{{Role: "user", Content: "ping"}},
	)
	latency := time.Since(start).Milliseconds()
	if callErr != nil {
		return &TestResult{
			OK:        false,
			Provider:  cfg.Provider,
			Model:     cfg.Model,
			LatencyMs: latency,
			Error:     callErr.Error(),
		}, nil
	}
	return &TestResult{
		OK:        true,
		Provider:  cfg.Provider,
		Model:     cfg.Model,
		LatencyMs: latency,
		Reply:     strings.TrimSpace(reply),
	}, nil
}

func (s *Service) ListMessages(ctx context.Context, userID string) ([]StoredMessage, error) {
	items, err := s.repo.ListMessages(ctx, userID)
	if err != nil {
		return nil, errx.Internal("list copilot messages", err)
	}
	return items, nil
}

func (s *Service) ClearMessages(ctx context.Context, userID string) error {
	if err := s.repo.ClearMessages(ctx, userID); err != nil {
		return errx.Internal("clear copilot messages", err)
	}
	return nil
}

func (s *Service) MarkApplied(ctx context.Context, userID string, messageID int64) error {
	if err := s.repo.MarkApplied(ctx, userID, messageID); err != nil {
		return errx.Internal("mark copilot message applied", err)
	}
	return nil
}

func (s *Service) Chat(ctx context.Context, userID string, req ChatRequest) (*ChatResponse, error) {
	if len(req.Messages) == 0 {
		return nil, errx.Validation("empty_messages", "messages must contain at least one message")
	}
	if len(req.Messages) > 40 {
		req.Messages = req.Messages[len(req.Messages)-40:]
	}
	cleanMsgs := make([]ChatMessage, 0, len(req.Messages))
	for _, m := range req.Messages {
		role := strings.ToLower(strings.TrimSpace(m.Role))
		if role != "user" && role != "assistant" {
			return nil, errx.Validation("invalid_role", fmt.Sprintf("invalid message role %q", m.Role))
		}
		content := strings.TrimSpace(m.Content)
		if content == "" {
			continue
		}
		if len(content) > 16000 {
			content = content[:16000]
		}
		cleanMsgs = append(cleanMsgs, ChatMessage{Role: role, Content: content})
	}
	if len(cleanMsgs) == 0 {
		return nil, errx.Validation("empty_messages", "messages cannot all be empty")
	}

	cfg, plainKey, err := s.resolveRuntime(ctx)
	if err != nil {
		return nil, err
	}
	if !cfg.Enabled {
		return nil, errx.Validation("copilot_disabled", "AI Copilot is not configured or disabled. Open Copilot Settings to configure a provider (OpenAI, Ollama, Gemini, or Anthropic).")
	}

	includeDraft := true
	if req.IncludeDraftContext != nil {
		includeDraft = *req.IncludeDraftContext
	}
	autoFix := true
	if req.AutoFix != nil {
		autoFix = *req.AutoFix
	}

	var draft *syncbranch.WorkingDraft
	if includeDraft && s.syncSvc != nil {
		if d, err := s.syncSvc.ReadWorkingDraft(ctx); err == nil {
			draft = &d
		}
	}

	initialDocs := selectInitialDocs(req.CurrentPath, cleanMsgs)
	turnContext, loaded := buildTurnContextSuffix(draft, req.CurrentPath, initialDocs)

	workingMsgs := append([]ChatMessage(nil), cleanMsgs...)
	if turnContext != "" {
		lastIdx := len(workingMsgs) - 1
		workingMsgs[lastIdx].Content += turnContext
	}

	var reply string
	lookupRounds := 0

	for round := 0; round <= maxLookupRounds; round++ {
		reply, err = callProvider(
			ctx, s.client,
			cfg.Provider, cfg.Endpoint, cfg.Model, plainKey,
			cfg.Temperature, cfg.MaxTokens,
			staticSystemPrompt, workingMsgs,
		)
		if err != nil {
			return nil, errx.Validation("copilot_provider_error", err.Error())
		}
		if round == maxLookupRounds {
			break
		}
		lookupReq := extractLookupRequest(reply)
		if lookupReq == nil {
			break
		}
		lookupRounds++
		resultText, _ := fulfillLookup(lookupReq, loaded, draft)
		workingMsgs = append(workingMsgs,
			ChatMessage{Role: "assistant", Content: reply},
			ChatMessage{Role: "user", Content: resultText},
		)
	}

	bundle := extractConfigBundle(reply)
	var validation *ValidationReport
	repaired := false

	if len(bundle) > 0 && s.configOps != nil {
		validation = s.validateBundle(ctx, bundle)
		if !validation.Valid && autoFix {
			var extraSpecs strings.Builder
			for _, docID := range inferRepairDocs(validation.Error, loaded) {
				if body, ok := resolveDoc(docID); ok {
					loaded[docID] = true
					extraSpecs.WriteString("\n")
					extraSpecs.WriteString(body)
					extraSpecs.WriteString("\n")
				}
			}
			repairPrompt := fmt.Sprintf(
				"The generated velda-config JSON failed Velda Control Plane dry-run validation with error:\n%s\n%s\nPlease fix the JSON so it passes validation and return the corrected explanation + ```velda-config JSON block.",
				validation.Error,
				extraSpecs.String(),
			)
			repairMsgs := append(append([]ChatMessage(nil), workingMsgs...),
				ChatMessage{Role: "assistant", Content: reply},
				ChatMessage{Role: "user", Content: repairPrompt},
			)
			if fixedReply, fixErr := callProvider(
				ctx, s.client,
				cfg.Provider, cfg.Endpoint, cfg.Model, plainKey,
				cfg.Temperature, cfg.MaxTokens,
				staticSystemPrompt, repairMsgs,
			); fixErr == nil {
				if fixedBundle := extractConfigBundle(fixedReply); len(fixedBundle) > 0 {
					fixedVal := s.validateBundle(ctx, fixedBundle)
					reply = fixedReply
					bundle = fixedBundle
					validation = fixedVal
					repaired = fixedVal.Valid
				}
			}
		}
	}

	loadedList := sortedLoadedKeys(loaded)
	var assistantMsgID int64
	if strings.TrimSpace(userID) != "" {
		lastUser := cleanMsgs[len(cleanMsgs)-1]
		if lastUser.Role == "user" {
			_, _ = s.repo.InsertMessage(ctx, userID, StoredMessage{
				Role:    "user",
				Content: lastUser.Content,
			})
		}
		if id, insErr := s.repo.InsertMessage(ctx, userID, StoredMessage{
			Role:         "assistant",
			Content:      reply,
			Bundle:       bundle,
			Validation:   validation,
			Repaired:     repaired,
			LoadedDocs:   loadedList,
			LookupRounds: lookupRounds,
			Provider:     cfg.Provider,
			Model:        cfg.Model,
		}); insErr == nil {
			assistantMsgID = id
		}
	}

	return &ChatResponse{
		MessageID:    assistantMsgID,
		Reply:        reply,
		Bundle:       bundle,
		Validation:   validation,
		Repaired:     repaired,
		LoadedDocs:   loadedList,
		LookupRounds: lookupRounds,
		Provider:     cfg.Provider,
		Model:        cfg.Model,
	}, nil
}

func (s *Service) validateBundle(ctx context.Context, raw json.RawMessage) *ValidationReport {
	var imp configops.ImportRequest
	if err := json.Unmarshal(raw, &imp); err != nil {
		return &ValidationReport{Valid: false, Error: "invalid JSON structure: " + err.Error()}
	}
	if strings.TrimSpace(imp.Mode) == "" {
		imp.Mode = "merge"
	}
	res, err := s.configOps.DryRunApply(ctx, imp)
	if err != nil {
		return &ValidationReport{Valid: false, Mode: imp.Mode, Error: err.Error()}
	}
	return &ValidationReport{
		Valid:     true,
		Mode:      res.Mode,
		Listeners: res.Listeners,
		Upstreams: res.Upstreams,
		TLS:       res.TLS,
		ETPs:      res.ETPs,
		Plugins:   res.Plugins,
		Routes:    res.Routes,
		Summary:   res.Note,
	}
}
