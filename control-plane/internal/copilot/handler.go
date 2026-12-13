package copilot

import (
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) GetSettings(c *gin.Context) {
	cfg, err := h.svc.GetSettings(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, cfg)
}

func (h *Handler) UpdateSettings(c *gin.Context) {
	var req struct {
		Provider    string   `json:"provider"`
		Endpoint    string   `json:"endpoint"`
		Model       string   `json:"model"`
		APIKey      string   `json:"api_key"`
		Temperature *float64 `json:"temperature,omitempty"`
		MaxTokens   *int     `json:"max_tokens,omitempty"`
		Enabled     *bool    `json:"enabled,omitempty"`
	}
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	provider := strings.ToLower(strings.TrimSpace(req.Provider))
	if !isValidProvider(provider) {
		errx.Write(c, errx.Validation("invalid_provider", fmt.Sprintf("provider must be 'openai', 'gemini', or 'anthropic', got %q", req.Provider)))
		return
	}
	endpoint := strings.TrimRight(strings.TrimSpace(req.Endpoint), "/")
	if endpoint == "" {
		endpoint = defaultEndpointFor(provider)
	}
	u, err := url.ParseRequestURI(endpoint)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		errx.Write(c, errx.Validation("invalid_endpoint", "endpoint must be a valid http:// or https:// URL"))
		return
	}
	model := strings.TrimSpace(req.Model)
	if model == "" {
		model = defaultModelFor(provider)
	}
	temp := 0.2
	if req.Temperature != nil {
		if *req.Temperature < 0 || *req.Temperature > 2 {
			errx.Write(c, errx.Validation("invalid_temperature", "temperature must be between 0.0 and 2.0"))
			return
		}
		temp = *req.Temperature
	}
	maxTokens := 2048
	if req.MaxTokens != nil {
		if *req.MaxTokens < 128 || *req.MaxTokens > 16384 {
			errx.Write(c, errx.Validation("invalid_max_tokens", "max_tokens must be between 128 and 16384"))
			return
		}
		maxTokens = *req.MaxTokens
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	cfg, err := h.svc.UpdateSettings(c.Request.Context(), provider, endpoint, model, strings.TrimSpace(req.APIKey), temp, maxTokens, enabled)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, cfg)
}

func (h *Handler) TestConnection(c *gin.Context) {
	res, err := h.svc.TestConnection(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}

func (h *Handler) ListMessages(c *gin.Context) {
	uid := strings.TrimSpace(c.GetString(middleware.ActorIDContextKey))
	if uid == "" {
		if name := strings.TrimSpace(c.GetString(middleware.ActorNameContextKey)); name != "" {
			uid = "actor:" + name
		}
	}
	items, err := h.svc.ListMessages(c.Request.Context(), uid)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items})
}

func (h *Handler) ClearMessages(c *gin.Context) {
	uid := strings.TrimSpace(c.GetString(middleware.ActorIDContextKey))
	if uid == "" {
		if name := strings.TrimSpace(c.GetString(middleware.ActorNameContextKey)); name != "" {
			uid = "actor:" + name
		}
	}
	if err := h.svc.ClearMessages(c.Request.Context(), uid); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"cleared": true})
}

func (h *Handler) MarkApplied(c *gin.Context) {
	id, err := strconv.ParseInt(c.Param("id"), 10, 64)
	if err != nil || id <= 0 {
		errx.Write(c, errx.Validation("invalid_id", "message id must be a positive integer"))
		return
	}
	uid := strings.TrimSpace(c.GetString(middleware.ActorIDContextKey))
	if uid == "" {
		if name := strings.TrimSpace(c.GetString(middleware.ActorNameContextKey)); name != "" {
			uid = "actor:" + name
		}
	}
	if err := h.svc.MarkApplied(c.Request.Context(), uid, id); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"applied": true})
}

func (h *Handler) Chat(c *gin.Context) {
	var req struct {
		Messages            []ChatMessage `json:"messages"`
		IncludeDraftContext *bool         `json:"include_draft_context,omitempty"`
		AutoFix             *bool         `json:"auto_fix,omitempty"`
		CurrentPath         string        `json:"current_path,omitempty"`
	}
	if err := c.ShouldBindJSON(&req); err != nil {
		errx.Write(c, errx.Validation("invalid_json", err.Error()))
		return
	}
	if len(req.Messages) == 0 {
		errx.Write(c, errx.Validation("empty_messages", "messages must contain at least one message"))
		return
	}
	if len(req.Messages) > 40 {
		req.Messages = req.Messages[len(req.Messages)-40:]
	}
	cleanMsgs := make([]ChatMessage, 0, len(req.Messages))
	for _, m := range req.Messages {
		role := strings.ToLower(strings.TrimSpace(m.Role))
		if role != "user" && role != "assistant" {
			errx.Write(c, errx.Validation("invalid_role", fmt.Sprintf("invalid message role %q", m.Role)))
			return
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
		errx.Write(c, errx.Validation("empty_messages", "messages cannot all be empty"))
		return
	}
	includeDraft := true
	if req.IncludeDraftContext != nil {
		includeDraft = *req.IncludeDraftContext
	}
	autoFix := true
	if req.AutoFix != nil {
		autoFix = *req.AutoFix
	}
	uid := strings.TrimSpace(c.GetString(middleware.ActorIDContextKey))
	if uid == "" {
		if name := strings.TrimSpace(c.GetString(middleware.ActorNameContextKey)); name != "" {
			uid = "actor:" + name
		}
	}

	res, err := h.svc.Chat(c.Request.Context(), user.ActorFromContext(c), uid, cleanMsgs, includeDraft, autoFix, req.CurrentPath)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, res)
}
