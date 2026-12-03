# CRust v2.0 아키텍처 설계서: 글로벌 결제 게이트웨이 & 플러그인 시스템

> 작성일: 2026-12-03  
> 대상: `CRust (rust_board)` v2.0 & `1clickmake/crust_plugin` 모노레포  
> 방향: **해외 90% : 국내 10%** 배포용 오픈소스 프레임워크 · 원클릭 플러그인 생태계

---

## 1. 전체 2층 레이어 아키텍처

CRust v2.0은 **결제 통로(Gateway)**와 **비즈니스 기능(Plugin)**을 완전히 분리합니다.

```text
┌─────────────────────────────────────────────────────────────────┐
│  [상위 비즈니스 플러그인] (GitHub crust_plugin 마켓에서 선택 설치) │
│   ├─ sponsor/   (커피 후원 · 프로 서포터 뱃지)                   │
│   ├─ cshop/     (개인 쇼핑몰 — 차후 개발)                        │
│   └─ cmall/     (오픈마켓/입점몰 — 차후 개발)                    │
└───────────────────────────────┬─────────────────────────────────┘
                                │ 내부 HTTP/SDK + SSO JWT + Webhook Event
┌───────────────────────────────▼─────────────────────────────────┐
│  [CRust v2.0 코어 인프라]                                       │
│   ├─ Payment Gateway: Polar.sh + PayPal REST v2 (Trait 추상화)   │
│   ├─ Plugin Manager : 설치/업데이트/ON·OFF/리버스 프록시/헬스체크 │
│   ├─ Theme Slot     : {{ slot("...") }} 자동 위젯 렌더링         │
│   └─ Event Bus      : PaymentPaid / MemberJoined 등 내부 이벤트   │
└─────────────────────────────────────────────────────────────────┘
```

- **핵심 원칙**: `sponsor`, `cshop`, `cmall` 안에 Polar/PayPal 연동 코드를 중복 구현하지 않습니다. 모든 결제는 CRust 코어의 **Payment Gateway** 1곳을 통해 처리됩니다.

---

## 2. 공통 결제 게이트웨이 (`PaymentProvider` Trait — Polar + PayPal)

### 2.1 추상화 인터페이스 (`src/services/payment/mod.rs`)
```rust
#[async_trait]
pub trait PaymentProvider: Send + Sync {
    fn id(&self) -> &'static str; // "polar" | "paypal"
    async fn create_checkout(&self, req: CheckoutRequest) -> Result<CheckoutSession, AppError>;
    async fn verify_and_parse_webhook(&self, headers: &HeaderMap, body: &[u8]) -> Result<Option<PaymentEvent>, AppError>;
}
```

### 2.2 지원 게이트웨이 2종 (해외 90% 타겟)
1. **Polar.sh (`polar.rs`)** *(기존 구현 승격)*
   - Sandbox(`sandbox-api.polar.sh`) / Production(`api.polar.sh`) 전환
   - **Embedded Checkout (`@polar-sh/checkout`)** 기본 지원 (`embed_origin` 전달)
   - Standard Webhooks (`webhook-id`, `webhook-timestamp`, `webhook-signature`) HMAC-SHA256 검증
2. **PayPal REST API v2 (`paypal.rs`)** *(신규 추가)*
   - 환경: Sandbox(`api-m.sandbox.paypal.com`) / Live(`api-m.paypal.com`)
   - 설정 키 (`site_configs`):
     - `payment_paypal_enabled` (`"1"`/`"0"`)
     - `payment_paypal_mode` (`"sandbox"`/`"live"`)
     - `payment_paypal_client_id`
     - `payment_paypal_client_secret`
     - `payment_paypal_webhook_id`
   - 결제 흐름:
     1. `POST /v1/oauth2/token` (Basic Auth → Bearer Access Token 캐싱)
     2. `POST /v2/checkout/orders` (`intent: "CAPTURE"`, `purchase_units: [{ amount: { currency_code: "USD", value }, custom_id: order_no }]`) → `approve` URL 반환 (또는 PayPal JS SDK 모달용 `order_id` 반환)
     3. 승인 후 `POST /v2/checkout/orders/{id}/capture` 또는 웹훅 `PAYMENT.CAPTURE.COMPLETED` 수신 시 `POST /v1/notifications/verify-webhook-signature`로 검증 후 주문 완료!

### 2.3 통합 결제 API (코어 & 플러그인 공용)
- `GET /api/payment/config` → 활성화된 게이트웨이 목록(`polar`, `paypal`, `bank`), 모드, 상품 기본값 반환
- `POST /api/payment/checkout` → `{ provider: "polar" | "paypal", product_key, amount_cents, title, metadata }`
- `POST /api/payment/webhook/{provider}` → 서명 검증 후 `payment_orders` 갱신 + 설치된 플러그인에 완료 콜백/이벤트 전달

---

## 3. CRust v2.0 플러그인 매니저 기초

### 3.1 플러그인 유형 (2트랙)
1. **라이트 플러그인 (HTML/JS/CSS + JSON 설정팩)**
   - 바이너리 컴파일 없이 템플릿/위젯 + 슬롯 + API 호출만으로 동작 (예: **1차 `sponsor` 샘플**)
   - 설치 속도 1초 미만, OS/CPU 아키텍처 무관!
2. **사이드카 앱 플러그인 (독립 Rust 바이너리 + 템플릿팩)**
   - 향후 `cshop`, `cmall`처럼 DB 테이블과 비즈니스 로직이 큰 모듈
   - CRust가 내부 포트(`127.0.0.1:19101~`)로 프로세스 관리 + `/p/{plugin_id}/*` 자동 리버스 프록시 + 공유 SSO JWT 헤더(`X-CRust-Member`) 전달

### 3.2 `plugin.json` 표준 매니페스트 스펙
```json
{
  "id": "sponsor",
  "name": "Coffee & Pro Sponsor",
  "version": "1.0.0",
  "type": "light",
  "description": "Accept global coffee tips & sponsorships via Polar/PayPal",
  "author": "CMAKE",
  "min_crust_version": "2.0.0",
  "slots": [
    {
      "name": "board_top",
      "template": "widgets/banner.html",
      "boards": ["pro_apply", "*"]
    },
    {
      "name": "body_end",
      "template": "widgets/modal.html",
      "boards": ["pro_apply", "*"]
    }
  ],
  "admin_settings": [
    { "key": "coffee_usd", "label": "Coffee Price (USD)", "type": "number", "default": "1" },
    { "key": "headline", "label": "Banner Title", "type": "text", "default": "Buy us a coffee" }
  ],
  "payment": {
    "uses_gateway": true,
    "product_key": "coffee"
  }
}
```

### 3.3 테마 슬롯 (`{{ slot("...") }}`)
- MiniJinja 전역 함수 `slot(name, context)` 제공
- 현재 활성화된 플러그인 중 해당 슬롯을 구독한 플러그인의 위젯 HTML을 자동 렌더링
- 관리자 ON/OFF 만으로 템플릿 파일을 직접 수정하지 않고도 게시판 상단·사이드바·푸터·모달에 UI가 즉시 장착/해제됨

### 3.4 DB 테이블 (`plugins`)
```sql
CREATE TABLE IF NOT EXISTS installed_plugins (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    version TEXT NOT NULL,
    plugin_type TEXT NOT NULL DEFAULT 'light',
    enabled INTEGER NOT NULL DEFAULT 1,
    manifest_json TEXT NOT NULL DEFAULT '{}',
    config_json TEXT NOT NULL DEFAULT '{}',
    install_path TEXT NOT NULL DEFAULT '',
    port INTEGER NOT NULL DEFAULT 0,
    installed_at TEXT NOT NULL
);
```

### 3.5 관리자 화면 (`/admin/plugins`)
- **탭 1: 설치된 플러그인** — 활성화 토글(ON/OFF), 설정 편집(`admin_settings` 자동 폼 렌더링), 업데이트, 삭제
- **탭 2: 플러그인 마켓 (`crust_plugin`)** — GitHub `registry.json` 실시간 조회 → 원하는 폴더(`sponsor`, `cshop`, `cmall`)만 **원클릭 [설치]**

---

## 4. `1clickmake/crust_plugin` 모노레포 구조

단일 GitHub 저장소 안에 폴더별로 플러그인을 관리합니다.

```text
crust_plugin/
 ├── registry.json                 # 전체 플러그인 인덱스
 ├── .github/workflows/release.yml # 폴더별 tar.gz 자동 릴리즈
 ├── sponsor/                      # [1차 샘플] 라이트 플러그인
 │    ├── plugin.json
 │    └── widgets/
 │         ├── banner.html
 │         └── modal.html
 ├── cshop/                        # [예정] 개인 쇼핑몰 사이드카 플러그인
 └── cmall/                        # [예정] 오픈마켓/입점몰 사이드카 플러그인
```

### `registry.json` 포맷
```json
{
  "schema": 1,
  "updated_at": "2026-12-03",
  "plugins": [
    {
      "id": "sponsor",
      "name": "Coffee & Pro Sponsor",
      "version": "1.0.0",
      "type": "light",
      "summary": "Polar/PayPal Embedded Checkout coffee tip & sponsor widget",
      "download_url": "https://github.com/1clickmake/crust_plugin/releases/download/sponsor-v1.0.0/sponsor-v1.0.0.tar.gz",
      "folder": "sponsor"
    }
  ]
}
```

---

## 5. 1차 구현 마일스톤 순서
1. **Step 1 (Payment Gateway v2)**: `payment_service.rs`를 `Polar` + `PayPal REST v2` 어댑터 구조로 리팩토링 + `/admin/payment` UI에 PayPal 설정 탭 추가
2. **Step 2 (Plugin Manager 기초)**: `installed_plugins` 테이블, `plugin_service.rs`(GitHub `registry.json` 조회 + `.tar.gz` 다운로드/압축해제 + ON/OFF), `/admin/plugins` UI, MiniJinja `{{ slot(...) }}` 훅 구현
3. **Step 3 (`crust_plugin` 첫 샘플 `sponsor`)**: 로컬 `crust_plugin/sponsor/` 패키지 제작 및 CRust 관리자에서 원클릭 설치 → `pro_apply` 슬롯 자동 노출 & Polar/PayPal `$1` 결제 검증
