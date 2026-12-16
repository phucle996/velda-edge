package netguard

import "testing"

func TestValidateOutboundURL(t *testing.T) {
	t.Setenv("VELDA_ALLOW_PRIVATE_UPSTREAMS", "")
	blocked := []string{
		"http://127.0.0.1:8080/health",
		"http://169.254.169.254/latest/meta-data/",
		"http://10.0.0.1:9090/",
		"http://[::1]:8080/",
		"http://localhost/admin",
		"file:///etc/passwd",
	}
	for _, u := range blocked {
		if err := ValidateOutboundURL(u, false); err == nil {
			t.Fatalf("expected %q to be blocked", u)
		}
	}
	if err := ValidateOutboundURL("http://example.com", true); err == nil {
		t.Fatalf("expected http:// to be rejected when requireHTTPS=true")
	}
	if err := ValidateOutboundURL("https://example.com/hook", true); err != nil {
		t.Fatalf("expected public https URL to pass: %v", err)
	}
}
