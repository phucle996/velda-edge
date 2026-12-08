package config

import (
	"os"
	"strconv"
	"strings"
)

type Config struct {
	AdminAddr         string
	AdminTLSCertFile  string
	AdminTLSKeyFile   string
	SyncAddr          string
	SyncTLSCertFile   string
	SyncTLSKeyFile    string
	SyncTLSClientCA   string
	DatabaseURL       string
	SQLitePath        string
	GinMode           string
	AdminToken        string
	AdminTokenFile    string
	SyncToken         string
	SyncTokenFile     string
	BootstrapUser     string
	BootstrapPassword string
	CookieSecure       bool
	AuditRetentionDays int
	SecretKey          string
	SecretKeyPrev      []string
	AIProvider         string
	AIEndpoint         string
	AIModel            string
	AIAPIKey           string
}

func Load() Config {
	adminAddr := envOr("VELDA_CP_ADMIN_ADDR", ":8080")
	syncAddr := envOr("VELDA_CP_SYNC_ADDR", ":8443")
	dbURL := strings.TrimSpace(os.Getenv("VELDA_CP_DATABASE_URL"))
	sqlitePath := envOr("VELDA_CP_SQLITE_PATH", "./data/velda-cp.db")
	ginMode := envOr("GIN_MODE", "release")

	adminCert := strings.TrimSpace(os.Getenv("VELDA_CP_ADMIN_TLS_CERT_FILE"))
	adminKey := strings.TrimSpace(os.Getenv("VELDA_CP_ADMIN_TLS_KEY_FILE"))
	syncCert := strings.TrimSpace(os.Getenv("VELDA_CP_SYNC_TLS_CERT_FILE"))
	syncKey := strings.TrimSpace(os.Getenv("VELDA_CP_SYNC_TLS_KEY_FILE"))
	syncCA := strings.TrimSpace(os.Getenv("VELDA_CP_SYNC_TLS_CLIENT_CA_FILE"))

	cookieSecureRaw := strings.TrimSpace(os.Getenv("VELDA_CP_COOKIE_SECURE"))
	cookieSecure := strings.EqualFold(cookieSecureRaw, "true") || (cookieSecureRaw == "" && adminCert != "")

	auditRetentionDays := 30
	if raw := strings.TrimSpace(os.Getenv("VELDA_CP_AUDIT_RETENTION_DAYS")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n >= 1 && n <= 365 {
			auditRetentionDays = n
		}
	}

	var prevKeys []string
	if rawPrev := strings.TrimSpace(os.Getenv("VELDA_CP_SECRET_KEY_PREV")); rawPrev != "" {
		for _, part := range strings.Split(rawPrev, ",") {
			if k := strings.TrimSpace(part); k != "" {
				prevKeys = append(prevKeys, k)
			}
		}
	}

	return Config{
		AdminAddr:          adminAddr,
		AdminTLSCertFile:   adminCert,
		AdminTLSKeyFile:    adminKey,
		SyncAddr:           syncAddr,
		SyncTLSCertFile:    syncCert,
		SyncTLSKeyFile:     syncKey,
		SyncTLSClientCA:    syncCA,
		DatabaseURL:        dbURL,
		SQLitePath:         sqlitePath,
		GinMode:            ginMode,
		AdminToken:         strings.TrimSpace(os.Getenv("VELDA_CP_ADMIN_TOKEN")),
		AdminTokenFile:     strings.TrimSpace(os.Getenv("VELDA_CP_ADMIN_TOKEN_FILE")),
		SyncToken:          strings.TrimSpace(os.Getenv("VELDA_CP_SYNC_TOKEN")),
		SyncTokenFile:      strings.TrimSpace(os.Getenv("VELDA_CP_SYNC_TOKEN_FILE")),
		BootstrapUser:      strings.TrimSpace(os.Getenv("VELDA_CP_ADMIN_USER")),
		BootstrapPassword:  os.Getenv("VELDA_CP_ADMIN_PASSWORD"),
		CookieSecure:       cookieSecure,
		AuditRetentionDays: auditRetentionDays,
		SecretKey:          strings.TrimSpace(os.Getenv("VELDA_CP_SECRET_KEY")),
		SecretKeyPrev:      prevKeys,
		AIProvider:         strings.TrimSpace(os.Getenv("VELDA_CP_AI_PROVIDER")),
		AIEndpoint:         strings.TrimSpace(os.Getenv("VELDA_CP_AI_ENDPOINT")),
		AIModel:            strings.TrimSpace(os.Getenv("VELDA_CP_AI_MODEL")),
		AIAPIKey:           strings.TrimSpace(os.Getenv("VELDA_CP_AI_API_KEY")),
	}
}

func envOr(key, fallback string) string {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return fallback
}
