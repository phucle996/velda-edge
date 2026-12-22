package main

import (
	"context"
	"crypto/tls"
	"errors"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/aigw"
	"github.com/phucle/velda-edge/control-plane/internal/audit"
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/console"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/copilot"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/obs"
	"github.com/phucle/velda-edge/control-plane/internal/platform/config"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user/account"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
	"github.com/phucle/velda-edge/control-plane/internal/user/rbac"
)

func main() {
	if len(os.Args) > 1 && os.Args[1] == "healthcheck" {
		runHealthcheck()
		return
	}

	cfg := config.Load()
	gin.SetMode(cfg.GinMode)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	adminTLS, err := buildServerTLSConfig(middleware.PlaneConsole, cfg.AdminTLSCertFile, cfg.AdminTLSKeyFile, "")
	if err != nil {
		log.Fatalf("[ControlPlane] invalid %s TLS config: %v", middleware.PlaneConsole, err)
	}
	syncTLS, err := buildServerTLSConfig(middleware.PlaneSync, cfg.SyncTLSCertFile, cfg.SyncTLSKeyFile, cfg.SyncTLSClientCA)
	if err != nil {
		log.Fatalf("[ControlPlane] invalid %s TLS config: %v", middleware.PlaneSync, err)
	}

	localKey := cfg.SecretKey
	localKeySrc := "env"
	if cfg.CPLocalKeyFile != "" {
		loaded, err := secretbox.LoadLocalKeyFromFile(cfg.CPLocalKeyFile)
		if err != nil {
			log.Fatalf("[ControlPlane] failed to load VELDA_CP_LOCAL_KEY_FILE %q: %v", cfg.CPLocalKeyFile, err)
		}
		localKey = loaded
		localKeySrc = "file"
	}
	secrets := secretbox.NewWithFallbacks(localKey, cfg.SecretKeyPrev)
	if !secrets.Enabled() || len(strings.TrimSpace(localKey)) < 16 {
		log.Fatalf("[ControlPlane] VELDA_CP_LOCAL_KEY_FILE or VELDA_CP_SECRET_KEY (>= 16 chars) is required")
	}
	var dpSealer *secretbox.DPSealer
	if cfg.DPSealPubFile != "" {
		loaded, err := secretbox.NewDPSealerFromFile(cfg.DPSealPubFile)
		if err != nil {
			log.Fatalf("[ControlPlane] failed to load VELDA_DP_SEAL_PUB_FILE %q: %v", cfg.DPSealPubFile, err)
		}
		dpSealer = loaded
		log.Printf("[ControlPlane] crypto: cp_local=%s dp_seal_pub=enabled key_id=%s", localKeySrc, dpSealer.KeyIDHex())
	} else {
		log.Printf("[ControlPlane] crypto: cp_local=%s dp_seal_pub=disabled (set VELDA_DP_SEAL_PUB_FILE for zero-trust DP envelope sealing)", localKeySrc)
	}

	store, err := db.Open(ctx, cfg.DatabaseURL, cfg.SQLitePath)
	if err != nil {
		log.Fatalf("[ControlPlane] storage initialization failed: %v", err)
	}
	defer store.Close()
	if store.IsPostgres() {
		log.Printf("[ControlPlane] storage=postgres (external HA mode with LISTEN/NOTIFY)")
	} else {
		log.Printf("[ControlPlane] storage=sqlite path=%q (single-node embedded mode; set VELDA_CP_DATABASE_URL=postgres://... for multi-replica HA)", store.DSN)
	}

	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{
		CookieSecure: cfg.CookieSecure,
	})
	defer authSvc.Close()
	if err := authSvc.Bootstrap(ctx, cfg.BootstrapUser, cfg.BootstrapPassword); err != nil {
		log.Fatalf("[ControlPlane] auth bootstrap failed: %v", err)
	}
	authSvc.StartInvalidationListener(ctx)

	rbacSvc := rbac.NewService(rbac.NewRepository(store, secrets), authSvc)
	accountSvc := account.NewService(account.NewRepository(store, secrets), authSvc)

	auditRepo := audit.NewRepository(store, audit.Options{
		RetentionDays: cfg.AuditRetentionDays,
	})
	auditRepo.Start(ctx)
	defer auditRepo.Close()
	listenerRepo := listener.NewRepository(store)
	upstreamRepo := upstream.NewRepository(store)
	tlsRepo := tlspkg.NewRepository(store)
	etpRepo := etp.NewRepository(store)
	pluginRepo := plugin.NewRepository(store)
	containerRepo := container.NewRepository(store)
	containerSvc := container.NewService(containerRepo)
	routeRepo := route.NewRepository(store)
	aigwRepo := aigw.NewRepository(store, secrets, dpSealer)

	syncSvc := syncbranch.NewService(store, secrets, dpSealer, listenerRepo, upstreamRepo, tlsRepo, etpRepo, pluginRepo, routeRepo)
	if err := syncSvc.LoadActiveCache(ctx); err != nil {
		log.Fatalf("[ControlPlane] load active release cache failed: %v", err)
	}
	syncSvc.StartReplicaListener(ctx)

	configSvc := configops.NewService(store, secrets, dpSealer, syncSvc)
	changeSvc := changeops.NewService(store, secrets, dpSealer, syncSvc, configSvc, rbacSvc)
	configSvc.SetImportStager(changeSvc.StageImportCommit)

	obsSvc := obs.NewService(store, secrets)
	obsSvc.StartAlertEvaluator(ctx)
	copilotSvc := copilot.NewService(store, secrets, copilot.EnvDefaults{
		Provider: cfg.AIProvider,
		Endpoint: cfg.AIEndpoint,
		Model:    cfg.AIModel,
		APIKey:   cfg.AIAPIKey,
	}, syncSvc, configSvc)

	mw := middleware.Set{
		Admin: authSvc.AdminMiddleware(),
		Sync:  authSvc.SyncMiddleware(),
		Perm:  authSvc.RequirePermissions,
	}

	recordAudit := func(_ context.Context, e middleware.AuditEvent) {
		auditRepo.Enqueue(audit.Entry{
			RequestID:  e.RequestID,
			ActorID:    e.ActorID,
			ActorName:  e.ActorName,
			Method:     e.Method,
			Path:       e.Path,
			StatusCode: e.StatusCode,
			RemoteIP:   e.RemoteIP,
			DurationUs: e.DurationUs,
			DurationMs: e.DurationMs,
		})
	}

	adminRouter := gin.New()
	_ = adminRouter.SetTrustedProxies(nil)
	adminRouter.Use(gin.Recovery(), middleware.AccessLog(middleware.PlaneConsole, recordAudit))
	adminRouter.GET("/healthz", func(c *gin.Context) {
		if ctx.Err() != nil {
			c.Status(http.StatusServiceUnavailable)
			return
		}
		pingCtx, cancel := context.WithTimeout(c.Request.Context(), 2*time.Second)
		defer cancel()
		if err := store.Ping(pingCtx); err != nil {
			c.Status(http.StatusServiceUnavailable)
			return
		}
		c.Status(http.StatusOK)
	})
	adminRouter.GET("/metrics", middleware.WithTimeout(5*time.Second), func(c *gin.Context) {
		c.Data(http.StatusOK, "text/plain; version=0.0.4; charset=utf-8", []byte(syncSvc.RenderMetrics(c.Request.Context())))
	})

	v1 := adminRouter.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	rbac.RegisterRoutes(v1, rbacSvc, mw, authSvc.RequireAnyPermission)
	account.RegisterRoutes(v1, accountSvc, mw)
	audit.RegisterRoutes(v1, auditRepo, mw)
	changeops.RegisterResourceRoutes(v1, changeSvc, mw)
	container.RegisterRoutes(v1, containerSvc, mw)
	syncbranch.RegisterAdminRoutes(v1, syncSvc, mw, authSvc.RequireAnyPermission)
	configops.RegisterRoutes(v1, configSvc, mw)
	changeops.RegisterRoutes(v1, changeSvc, mw)
	aigw.RegisterRoutes(v1, aigwRepo, mw, authSvc.RequireAnyPermission, syncSvc.TriggerAIRefresh)
	obs.RegisterRoutes(v1, obsSvc, mw)
	copilot.RegisterRoutes(v1, copilotSvc, mw)
	console.RegisterRoutes(adminRouter)

	syncRouter := gin.New()
	_ = syncRouter.SetTrustedProxies(nil)
	syncRouter.Use(gin.Recovery(), middleware.AccessLog(middleware.PlaneSync, nil))
	syncbranch.RegisterSyncRoutes(syncRouter, syncSvc, mw.Sync)
	syncbranch.RegisterSyncArtifactRoute(syncRouter, mw.Sync, container.ServeSyncArtifact(containerSvc))

	adminSrv := &http.Server{
		Addr:              cfg.AdminAddr,
		Handler:           adminRouter,
		TLSConfig:         adminTLS,
		ReadHeaderTimeout: 10 * time.Second,
		ReadTimeout:       30 * time.Second,
		WriteTimeout:      75 * time.Second,
		IdleTimeout:       60 * time.Second,
	}
	syncSrv := &http.Server{
		Addr:              cfg.SyncAddr,
		Handler:           syncRouter,
		TLSConfig:         syncTLS,
		ReadHeaderTimeout: 10 * time.Second,
		ReadTimeout:       15 * time.Second,
		WriteTimeout:      30 * time.Second,
		IdleTimeout:       60 * time.Second,
	}

	errCh := make(chan error, 2)
	go servePlane(middleware.PlaneConsole, adminSrv, adminTLS, errCh)
	go servePlane(middleware.PlaneSync, syncSrv, syncTLS, errCh)

	if syncTLS == nil {
		log.Printf("[ControlPlane] WARNING: Sync port %s running without TLS (enable mTLS in production)", cfg.SyncAddr)
	}

	select {
	case <-ctx.Done():
		log.Printf("[ControlPlane] shutdown signal received")
	case err := <-errCh:
		log.Printf("[ControlPlane] server error: %v", err)
		stop()
	}

	shutCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	_ = adminSrv.Shutdown(shutCtx)
	_ = syncSrv.Shutdown(shutCtx)
	auditRepo.Close()
	log.Printf("[ControlPlane] stopped cleanly")
}

func servePlane(name string, srv *http.Server, tlsCfg *tls.Config, errCh chan<- error) {
	mode := "http"
	if tlsCfg != nil {
		if tlsCfg.ClientAuth == tls.RequireAndVerifyClientCert {
			mode = "mtls"
		} else {
			mode = "https"
		}
	}
	log.Printf("[ControlPlane] listening %s plane on %s (%s)", name, srv.Addr, mode)

	var err error
	if tlsCfg != nil {
		err = srv.ListenAndServeTLS("", "")
	} else {
		err = srv.ListenAndServe()
	}
	if err != nil && !errors.Is(err, http.ErrServerClosed) {
		errCh <- err
	}
}

func runHealthcheck() {
	cfg := config.Load()
	_, port, err := net.SplitHostPort(cfg.AdminAddr)
	if err != nil || port == "" {
		port = "8080"
	}
	scheme := "http"
	transport := &http.Transport{}
	if cfg.AdminTLSCertFile != "" && cfg.AdminTLSKeyFile != "" {
		scheme = "https"
		transport.TLSClientConfig = &tls.Config{InsecureSkipVerify: true}
	}
	client := &http.Client{Timeout: 2 * time.Second, Transport: transport}
	resp, err := client.Get(scheme + "://127.0.0.1:" + port + "/healthz")
	if err != nil {
		os.Exit(1)
	}
	_ = resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		os.Exit(1)
	}
}
