# `selfware.design` — Static Website (`v0.9.17` · Mobile `v0.10.0-alpha.1`)

Pure static HTML5 + modern CSS + vanilla ES6 JS + verified JSON data (`data/site_data.json`). Zero build toolchains, zero frameworks, zero trackers, zero fake `setTimeout` telemetry animations. Includes interactive verified receipts for all **71 real physical iOS & Android devices**, **36 minimal local FunctionGemma-270M (`205.86 MiB` `Q8L-EMBQ4`) capability cases**, and **24 verified Windows/macOS/Mobile web browsers**.

## Directory Layout

```text
website/
├── index.html                    # Semantic HTML5, SEO/OG/JSON-LD, pre-paint Place × Era × Theme boot
├── styles.css                    # 17-Place × 10-Era × Light/Dark WCAG AA/AAA CSS token engine
├── app.js                        # Real interactive artifact inspectors + draggable Floating Phi Orb
├── data/
│   └── site_data.json            # Verified Lean 4 rows, multi-silicon tok/s, 12 HAL budgets, 10 micro-apps
├── assets/
│   ├── selfware-phi-icon.svg     # Vector brand mark & favicon (confined warm fox palette)
│   └── eras/                     # 4 archival studio plates (1894, 1927, 1962, 1984)
└── README.md
```

## Local Preview

Because `app.js` loads `data/site_data.json` over HTTP, serve `website/` with any static HTTP server:

```bash
cd website
python3 -m http.server 8765 --bind 127.0.0.1
```

Open `http://127.0.0.1:8765/` in your browser.

### Direct URL Parameters (Shareable Place × Era × Polarity Links)

- Default Architectural Light: `http://127.0.0.1:8765/?place=zurich&era=2026&theme=light`
- Studio Carbon Dark: `http://127.0.0.1:8765/?place=zurich&era=2026&theme=dark`
- Mostar 1890s Broadsheet: `http://127.0.0.1:8765/?place=mostar&era=1890s&theme=light`
- Čvrsnica 1980s Alpine Dark: `http://127.0.0.1:8765/?place=cvrsnica&era=1980s&theme=dark`

## Static Deployment

### 1. Cloudflare Pages

- **Build command:** *(none — leave empty)*
- **Build output directory:** `website`
- Optional `_headers` file for strict Content-Security-Policy (CSP):

```text
/*
  Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self';
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
  Permissions-Policy: camera=(), microphone=(), geolocation=(), bluetooth=(), usb=()
```

### 2. GitHub Pages

Publish the `website/` directory directly via GitHub Actions `actions/upload-pages-artifact@v3` with `path: website` and custom domain `selfware.design` (`CNAME`).

### 3. Nginx

```nginx
server {
    listen 443 ssl http2;
    server_name selfware.design www.selfware.design;
    root /var/www/selfware.design;
    index index.html;

    add_header Content-Security-Policy "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self';" always;
    add_header X-Content-Type-Options "nosniff" always;
    add_header Referrer-Policy "no-referrer" always;

    location /assets/ {
        expires 30d;
        add_header Cache-Control "public, immutable";
    }

    location / {
        try_files $uri $uri/ =404;
    }
}
```
