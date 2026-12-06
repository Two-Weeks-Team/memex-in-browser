# Memex in Browser

[English](README.md)

Chrome에서 읽은 것을 Mac에 저장하는 개인 메모리입니다. 페이지 구석의 작은 고양이가 그 기록이 지금 필요할 때 알려 줍니다. 후속 단계에서는 사람과 AI가 선택한 기록을 [하나의 공동 기억](docs/VISION.md#one-memory-for-the-memex-family)에 저장합니다.

> **상태: 사전 알파.** M3(0.5.0)는 선택한 기록의 MCP 조회, 확인을 거치는 Chrome 동작과 로컬 검증 실행을 추가합니다. [M3 수용 검증 기록](docs/M3_ACCEPTANCE.md)을 확인할 수 있습니다.

## 기능

- **뜻으로 다시 찾기:** 모든 Chrome 프로필에서 본 페이지를 한국어와 영어로 찾습니다.
- **나에 대한 위키:** 오래 읽은 페이지를 주제별로 정리합니다. 모든 문장에 원본 링크가 붙습니다.
- **YouTube 피드 기록:** 피드에 노출된 영상, 추천에서 누른 영상, 검색 결과에서 연 영상의 주제를 일주일 뒤 비교합니다. 영상 주제와 유입 경로를 저장합니다.
- **근거가 있을 때만 말하기:** "이 페이지는 5일 전 '업무' 프로필에서 12분 읽었어요." 같은 말만 합니다. 칭찬, 팁, 잡담은 하지 않습니다.

페이지 글 외에도 클릭, 페이지의 어느 부분이 얼마나 화면에 보였는지, 본 이미지, 페이지 종류와 가격 같은 페이지 특성을 기록합니다. 입력한 글과 검색 결과 페이지, 검색어 제안은 저장 대상에서 제외합니다. 마우스 움직임과 화면 녹화도 저장하지 않습니다. 전체 목록은 [기록하는 것](docs/VISION.md#what-is-recorded)에 있습니다.

## 구성

- **Chrome 확장**이 고양이를 그리고 페이지를 수집합니다.
- **Mac 앱**은 Swift MLX에서 검색용 [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2)와 위키용 [Qwen3](https://huggingface.co/Qwen/Qwen3-0.6B)를 실행합니다. Rust 코어가 데이터베이스를 관리합니다. Chrome은 같은 Rust URL·수집 규칙을 WebAssembly로 실행합니다. 저장한 페이지, FTS5 낱말 색인, 벡터는 SQLCipher 데이터베이스 한 곳에 보관합니다. 코어는 메모리에서 벡터를 검색하고 Unix 소켓으로 연결을 받습니다.
- 개인 기억은 Mac에서 처리합니다. MCP 연결은 선택한 기록과 도구에만 접근합니다. 외부 AI로 보내기 전에 전송 내용과 대상을 확인합니다.

필요한 것: 메모리 16 GB 이상의 Apple Silicon Mac, Google Chrome.

## 읽기 대시보드

사이드 패널에서 페이지를 저장한 뒤 대시보드를 열면 읽기 주제와 출처, 날짜별 방문 횟수, 프로필별 비중을 볼 수 있습니다. 주제를 선택해 Mac에서 위키를 생성할 수 있습니다. 문장을 고르기 전에 로컬 임베딩 모델과 언어 모델로 건강·금융 주제가 포함된 원문을 검사합니다. 각 문장에 원문 링크가 붙으며 위키는 Markdown으로 저장할 수 있습니다.

기록할 Chrome 프로필마다 대시보드에서 YouTube 수집을 켭니다. 같은 화면에서 해당 프로필의 YouTube 기록을 삭제할 수 있습니다. YouTube 비교는 화면에 보인 추천, 추천에서 누른 영상, 검색 결과에서 누른 영상을 집계합니다. 기록이 7일 쌓이면 비교표를 볼 수 있습니다. 영상 ID, 주제 분류, 유입 경로, 시각, Chrome 프로필을 저장합니다. 추천에서 누른 경우 해당 노출 ID도 같이 저장합니다. 검색어는 저장 대상에서 제외합니다.

## 소스에서 설치

메모리 16 GB 이상의 Apple Silicon Mac과 Google Chrome이 필요합니다. Swift 6.2 이상을 제공하는 Xcode와 Metal Toolchain, rustup으로 설치한 Rust를 준비합니다.

Memex를 사용할 macOS 계정에서 실행합니다. 기존 Memex를 업데이트한다면 Mac 메뉴 막대에서 **종료**를 먼저 누릅니다.

업그레이드 전 메뉴 막대의 **종료**를 선택하세요. 설치된 앱, 데이터 폴더, 네이티브 메시징 호스트 등록 및 Chrome에 등록된 확장 폴더의 비공개 복구 사본을 만들고 확인하세요. 기존 키체인 항목은 그대로 유지하세요. 데이터베이스는 이전 형식으로 자동 변환되지 않으므로 이전 앱으로 되돌릴 때는 업그레이드 전 데이터 사본이 필요합니다.

```sh
xcodebuild -downloadComponent MetalToolchain
xcrun metal --version
rustup toolchain install 1.100.0 --profile minimal --target wasm32-unknown-unknown
export RUSTUP_TOOLCHAIN=1.100.0
export PATH="$HOME/.cargo/bin:$PATH"
cargo install --locked wasm-bindgen-cli --version 0.2.130
git clone --branch v0.5.0 https://github.com/Two-Weeks-Team/memex-in-browser.git
cd memex-in-browser
scripts/install.sh
```

설치 스크립트는 Mac 앱을 빌드하고 서명합니다. 고정된 로컬 모델을 검증해 설치하고 Chrome 네이티브 호스트를 등록한 뒤 확장 프로그램 폴더를 출력합니다. 앱은 `~/Applications/Memex in Browser.app`에 설치됩니다. Apple Development 인증서와 ad hoc 로컬 서명을 지원합니다.

1. Chrome의 `chrome://extensions`에서 개발자 모드를 켜고 **압축해제된 확장 프로그램을 로드합니다**를 선택합니다. 설치 스크립트가 출력한 `extension` 폴더를 선택합니다.
2. 기억할 페이지에서 Chrome 도구 모음의 Memex를 누릅니다. 사이드 패널에 연결 상태가 표시되면 **이 페이지 저장**을 누릅니다.
3. **기억 검색**에 낱말을 입력하고 결과의 제목을 누르면 원본이 열립니다. 색인이 끝난 뒤에는 의미나 이미지 설명으로도 찾을 수 있습니다.

저장할 페이지는 사이드 패널에서 직접 선택합니다. 사용할 Chrome 프로필마다 확장을 로드합니다. 확장 폴더를 옮겼다면 새 위치에서 다시 로드합니다. 고정된 키로 같은 확장 ID를 유지합니다.

## 데이터와 네트워크

SQLCipher 데이터베이스에 수집 대상 URL과 제목·본문, 이미지 썸네일, 읽은 시간과 화면에 보인 영역, 수집 대상 클릭, 페이지 종류·언어·가격을 보관합니다. Chrome 프로필 ID와 이름, 사용자가 가져온 방문 기록의 URL과 제목, 검색 색인과 임베딩, 근거가 연결된 발화 기록과 위키 문장, 수집을 켠 YouTube 이벤트도 저장합니다. 읽기 주제와 프로필별 비중은 저장한 관측에서 계산합니다. 데이터베이스 키는 macOS 키체인에 보관합니다.

앱 데이터 폴더에는 설정, 기기 ID, 네이티브 호스트 설정과 진단용 릴레이 로그가 들어 있습니다. Chrome의 확장 로컬 저장소에는 프로필 이름, 숨긴 사이트와 수집 선택을 보관합니다. 입력한 값, YouTube 검색어, 제외된 목적지, 화면 캡처는 수집 기록 밖에 둡니다.

소스 빌드와 모델 설치 단계에서는 코드와 고정된 모델 파일을 내려받습니다. 이후 수집·색인·추론은 이 Mac에서 처리합니다. M2a는 합성 데이터 저장·색인·재시작·검색·삭제 중 Python 코어에서 외부 연결과 DNS 호출을 0건 관측했습니다. 일시적인 IPv6 루프백 바인드 2건이 관측됐습니다. 이 수치는 해당 작업에서 Python 감사 훅으로 측정한 결과입니다. [M2a 수용 검증과 측정 범위](https://github.com/Two-Weeks-Team/memex-in-browser/pull/4)

## 제거

`chrome://extensions`에서 각 프로필의 Memex 확장을 삭제합니다. Mac 메뉴 막대의 Memex에서 **종료**를 누릅니다. 앱과 데이터 폴더를 그대로 둔 채 소스 폴더에서 실행합니다.

```sh
scripts/uninstall.sh --purge
```

설치한 앱, Memex 데이터 폴더, 해당 키체인 항목, 이 설치가 등록한 네이티브 호스트를 지웁니다. Markdown으로 내보낸 위키는 내보낼 때 선택한 폴더에 있습니다.

## 문서

- [비전](docs/VISION.md): 무엇인지, 원칙, 기록하는 것, 범위 밖
- [로드맵](docs/ROADMAP.md): 단계, 통과 조건, 지금까지의 측정값
- [버전 관리와 릴리스 계획](docs/VERSIONING.md): 버전, 브랜치, PR, 릴리스
- [변경 기록](CHANGELOG.md)

## 라이선스

[Apache License 2.0](LICENSE)
