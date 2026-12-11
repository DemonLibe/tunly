# Для разработчиков Tunly

[← Вернуться к README](../README.md)

## Сборка из исходников

Понадобятся Node.js 22, pnpm 10, стабильный Rust и [системные зависимости Tauri](https://tauri.app/start/prerequisites/).

```bash
pnpm install --frozen-lockfile
pnpm fetch-core
pnpm tauri dev
```

Команда `pnpm fetch-core` скачивает sing-box 1.14.3 в `src-tauri/binaries/`. Путь к своему бинарнику можно задать переменной `TUNLY_SINGBOX`.

```bash
pnpm build                                              # TypeScript и Vite
cargo test --locked --manifest-path src-tauri/Cargo.toml  # Rust-тесты
pnpm tauri build                                        # установщик для текущей ОС
```

Для полной проверки конфигураций задайте `TUNLY_SINGBOX` путём к настоящему бинарнику перед запуском Rust-тестов. [GitHub Actions](../.github/workflows/release.yml) собирает установщики macOS и Windows и публикует релиз при обновлении ветки `release` или отправке тега `v*`.

## Структура проекта

| Путь | Назначение |
| --- | --- |
| [`src/`](../src) | Интерфейс React |
| [`src-tauri/src/`](../src-tauri/src) | Команды Tauri, состояние, конфигурация и запуск sing-box |
| [`scripts/`](../scripts) | Загрузка ядра sing-box |
| [`src-tauri/icons/`](../src-tauri/icons) | Значки установщиков и трея |
