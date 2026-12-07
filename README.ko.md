# Memex in Browser — Mac에서 쓰는 Chrome 로컬 기억

Memex in Browser는 Chrome에서 읽은 웹페이지를 다시 찾는 오픈소스 확장 프로그램과 macOS 앱입니다. 페이지를 저장하고 낱말, 의미, 이미지 설명으로 검색한 뒤 원본을 열 수 있습니다. 개인 기억은 내 Mac의 암호화된 데이터베이스에 보관합니다.

[소스에서 설치](#소스에서-설치) · [최신 공개 릴리스](https://github.com/Two-Weeks-Team/memex-in-browser/releases/latest) · [English guide](README.md)

현재 공개 버전은 Apple Silicon Mac용 **v0.5.0(사전 알파)**입니다. Mac 앱을 소스에서 빌드하고 Chrome 개발자 모드에서 확장을 로드합니다. [v0.5.0 릴리스 노트](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.5.0)

## Memex로 무엇을 할 수 있나요?

- **기억나는 주제로 페이지 다시 찾기.** 저장한 웹페이지를 한국어와 영어로 검색합니다. 그래프나 사진이 기억나면 이미지 설명으로 검색하고 결과에서 원본을 엽니다.
- **내가 읽은 글을 개인 위키로 정리하기.** 대시보드에서 읽기 주제와 출처를 보고, 문장마다 원문 링크가 달린 위키를 생성해 Markdown으로 내보냅니다.
- **YouTube 추천과 내가 누른 영상 비교하기.** Chrome 프로필마다 기록을 켭니다. 7일간의 기록이 쌓이면 추천에 표시된 영상, 추천에서 누른 영상, 검색 결과에서 연 영상의 주제를 비교합니다.
- **선택한 기억을 AI와 사용하기.** Claude Code나 Codex 같은 클라이언트에 허용할 기록과 도구를 고릅니다. 조회 기록을 보고 필요하면 접근을 취소합니다.

페이지 구석의 작은 고양이는 마지막으로 읽은 날짜처럼 저장한 기록으로 확인할 수 있는 내용을 알려줍니다. [변경 기록](CHANGELOG.md) · [M3 검증 결과](docs/M3_ACCEPTANCE.md)

## 소스에서 설치

**설치 요건.** 메모리 16GB 이상의 Apple Silicon Mac, Chrome 116 이상, Swift 6.2 이상을 제공하는 Xcode와 rustup으로 설치한 Rust가 필요합니다. Memex를 쓸 macOS 계정에서 실행하세요. 이 과정에서 도구, 소스, 고정된 모델 파일을 내려받습니다.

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

1. 홈 폴더의 응용 프로그램(`~/Applications`)에서 **Memex in Browser**를 엽니다. 설치 스크립트는 Mac 앱을 빌드하고 서명하며 로컬 모델을 검증해 설치합니다. Chrome 네이티브 호스트를 등록한 뒤 확장 폴더 경로를 표시합니다.
2. Chrome에서 `chrome://extensions`를 열고 **개발자 모드**를 켭니다. **압축해제된 확장 프로그램을 로드합니다**를 눌러 설치 스크립트가 출력한 `extension` 폴더를 선택합니다. Memex를 쓸 프로필마다 반복합니다. 릴리스 ZIP에는 확장 프로그램과 WASM이 들어 있으며, 같은 버전의 Mac 앱과 네이티브 호스트가 필요합니다.
3. 기억할 공개 웹페이지를 열고 Chrome 도구 모음에서 Memex를 클릭합니다. 사이드 패널에서 코어가 연결됐는지 확인하고 **이 페이지 저장**을 누릅니다.
4. **기억 검색**에 제목의 낱말을 입력하고 결과를 눌러 원본을 확인합니다. 색인이 끝나면 검색 모드를 **의미**나 **이미지 설명**으로 바꿔 검색할 수 있습니다.

### 기존 설치 업데이트

메뉴 막대의 **종료**를 눌러 Memex를 닫습니다. 기존 앱, 데이터 폴더, 네이티브 메시징 등록, Chrome에 등록된 확장 폴더의 비공개 복구 사본을 만들고 확인합니다. 기존 키체인 항목은 그대로 둡니다. 데이터베이스는 새 형식으로만 변환되므로 이전 앱으로 돌아갈 때는 업데이트 전 데이터 사본이 필요합니다. 같은 버전의 앱과 확장을 설치한 뒤 각 Chrome 프로필에서 확장을 다시 로드합니다. 폴더를 옮겨 다시 로드해도 고정된 키로 확장 ID가 유지됩니다.

## 자주 묻는 질문

### Chrome 방문 기록과 어떻게 다른가요?

Memex는 사용자가 저장한 페이지의 읽을 수 있는 본문까지 색인해 낱말과 의미로 검색합니다. 방문 기록 가져오기는 선택 기능이며 수집 대상 페이지의 URL과 제목을 보관합니다. 검색 결과에서 원본 웹페이지를 열 수 있습니다. [Memex가 기록하는 항목](docs/VISION.md#what-is-recorded)

### 기억 데이터는 어디에 저장되나요?

수집·색인·모델 추론은 Mac에서 처리합니다. 본문과 검색 색인은 SQLCipher에, 암호화 키는 macOS 키체인에 보관합니다. 숨긴 사이트와 수집 선택 등 프로필 설정은 Chrome 확장 프로그램의 로컬 저장소에 남습니다. 설치 단계에서는 코드와 모델 파일을 내려받습니다. [저장 항목과 제외 대상](docs/VISION.md#what-is-recorded)

### 브라우저에서 보는 것을 모두 기록하나요?

사이드 패널에서 페이지를 직접 저장합니다. YouTube 기록과 방문 기록 가져오기는 선택 기능입니다. 저장 대상 페이지에는 본문, 썸네일, 읽은 시간, 화면에 보인 영역, 클릭, 페이지 정보가 포함될 수 있습니다. 입력한 값, 시크릿 창, 검색 결과 페이지는 수집 대상에서 제외합니다. YouTube 기록에는 영상 ID, 주제와 유입 경로가 들어가며 검색어는 제외합니다. [수집 규칙과 제외 대상](docs/VISION.md#what-is-recorded)

### Claude Code나 Codex가 내 기억을 읽을 수 있나요?

로컬 MCP 연결을 직접 켜고 조회를 허용할 기록과 도구를 선택할 수 있습니다. AI 연결은 기본적으로 꺼져 있습니다. 노출 로그에서 조회한 내용을 확인할 수 있으며, 외부 AI로 전송할 때는 전송 내용과 대상을 확인합니다. [MCP 접근과 취소 검증](docs/M3_ACCEPTANCE.md)

### Chrome 웹 스토어에서 설치할 수 있나요?

현재 공개 버전 v0.5.0은 Mac 앱을 소스에서 빌드하고, Chrome에서 압축 해제된 확장을 로드해 사용합니다. [소스에서 설치](#소스에서-설치)

## 기술 구성

Chrome 확장은 Rust로 작성한 공통 수집·URL 규칙을 WebAssembly로 실행합니다. Rust 코어는 페이지, FTS5 낱말 색인, 임베딩을 하나의 SQLCipher 데이터베이스에 보관합니다. 벡터는 메모리에서 검색하고 로컬 Unix 소켓으로 통신합니다. Swift macOS 앱은 MLX에서 검색용 EmbeddingGemma 2와 읽기 위키용 Qwen3를 실행합니다. [로드맵과 측정값](docs/ROADMAP.md) · [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) · [Qwen3](https://huggingface.co/Qwen/Qwen3-0.6B)

## 제거

앱과 **이 Mac에 저장된 기억을 영구 삭제**하려면 `chrome://extensions`에서 각 프로필의 Memex를 삭제하고 메뉴 막대에서 Memex를 종료합니다. 앱과 데이터 폴더를 그대로 둔 상태에서 소스 폴더의 다음 명령을 실행합니다. 앱, 데이터, 암호화 키, 이 설치가 등록한 네이티브 호스트가 삭제됩니다. 이미 내보낸 Markdown 파일은 내보낸 폴더에 남습니다.

```sh
scripts/uninstall.sh --purge
```

## 프로젝트와 문서

- [프로젝트 비전과 공동 기억 계획](docs/VISION.md#one-memory-for-the-memex-family)
- [로드맵과 마일스톤 검증](docs/ROADMAP.md)
- [버전 관리와 릴리스 계획](docs/VERSIONING.md)
- [이슈 신고](https://github.com/Two-Weeks-Team/memex-in-browser/issues)
- [Apache License 2.0](LICENSE)
