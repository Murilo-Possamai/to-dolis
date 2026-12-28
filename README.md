<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="ui/icons/logo-type.svg">
    <img src="ui/icons/logo-type-light.svg" alt="to-dolis" width="420">
  </picture>
</p>

<p align="center">
  Gerenciador de tarefas para desktop, offline, com mapa mental e assistente de IA.<br>
  Windows e Linux. Escrito em Rust com <a href="https://slint.dev">Slint</a>.
</p>

---

O to-dolis guarda tudo num arquivo JSON local e não depende de conta nem de servidor. A IA é opcional: sem ela, o app funciona normalmente como lista de tarefas.

## Recursos

**Tarefas**
- Projetos, tarefas e subtarefas em árvore, com prioridade, data de entrega e notas
- Data e hora, prazo final, duração, etiquetas, repetição e lembretes com notificação do sistema
- Adição rápida em linguagem natural: `pagar luz amanhã 15h #casa !alta @contas`
- Captura rápida por atalho global (`Ctrl+Alt+Space`), com o app na bandeja
- Filtros salvos: `#projeto`, `@etiqueta`, `!alta`, `hoje`, `semana`, `atrasadas`, `|` para OU e `-` para excluir
- Automações: passar atrasadas para hoje, concluir em cascata e criar a próxima tarefa ao concluir uma
- Projetos em pastas, modelos de projeto, recentes, duplicar e lixeira
- Busca global (`Ctrl+K`), desfazer e refazer

**Visões**
- Lista, tabela ordenável, quadro (a fazer, fazendo, feito) e mapa mental para cada projeto
- Hoje, Próximos e calendário por mês ou por semana, com blocos de horário
- Relatórios de tarefas concluídas

**Mapa mental**
- Mostra os mesmos dados das outras visões do projeto
- Arrastar um card para cima de outro muda o pai da tarefa
- Recolher ramos, posicionar cards livremente, zoom e navegação pelo teclado

**Assistente**
- Chat lateral com Anthropic API, OpenRouter ou Claude Code (usa a assinatura, sem chave de API)
- Transforma um texto colado (e-mail, ata) em tarefas, quebra uma tarefa em etapas e planeja o dia
- O assistente só altera tarefas através do servidor MCP do próprio app e não executa comandos no sistema
- Indicador de cota de uso para Claude Code, Codex e outros clientes detectados na máquina

**Integração**
- Servidor MCP embutido em `http://127.0.0.1:47821/mcp`, disponível enquanto o app estiver aberto
- Permite que Claude Code, Cursor, VS Code e Claude Desktop leiam e editem suas tarefas

- API REST local para scripts, com as mesmas ferramentas
- Importa e exporta calendários `.ics`
- Pasta de tarefas configurável, para sincronizar por Dropbox, OneDrive ou Syncthing

**Interface**
- Tema escuro e claro, cor de destaque configurável e escala da interface
- Barra de título própria, bandeja do sistema, instância única e opção de abrir junto com o sistema
- Português e inglês

## Instalação

Baixe o executável em [Releases](https://github.com/Murilo-Possamai/to-dolis/releases/latest): `to-dolis-windows-x64.exe` ou `to-dolis-linux-x64` (no Linux, dê permissão com `chmod +x`). Não precisa instalar. Para compilar é preciso o [Rust](https://rustup.rs) (edição 2024).

```sh
git clone https://github.com/Murilo-Possamai/to-dolis.git
cd to-dolis
cargo build --release
```

O executável fica em `target/release/to-dolis` (`to-dolis.exe` no Windows).

No Linux, o renderizador Skia e o Slint precisam de algumas bibliotecas de sistema. Em Debian/Ubuntu:

```sh
sudo apt install build-essential clang pkg-config libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev
```

O atalho global da captura rápida funciona apenas em sessões X11; no Wayland, use `Ctrl+N` com o app aberto.

## Atalhos

| Atalho | Ação |
| --- | --- |
| `Ctrl+K` | Buscar |
| `Ctrl+N` | Nova tarefa |
| `Ctrl+Alt+Space` | Captura rápida, de qualquer programa (configurável) |
| `Ctrl+Z` / `Ctrl+Y` | Desfazer / refazer |
| `Tab` | Mapa: nova subtarefa do card selecionado |
| `Enter` | Mapa: nova tarefa irmã |
| `F2` / duplo clique | Mapa: renomear |
| `Espaço` | Mapa: concluir / reabrir |
| `Delete` | Mapa: excluir o card e seus filhos |
| `Ctrl+0` | Mapa: enquadrar tudo |
| `Ctrl` + roda | Mapa: zoom |

## MCP

Com o app aberto, adicione o servidor ao seu cliente. Para o Claude Code:

```sh
claude mcp add --transport http to-dolis http://127.0.0.1:47821/mcp
```

As instruções para Cursor, VS Code e Claude Desktop estão em **Configurações → MCP**, dentro do app.

Ferramentas expostas: `list_tasks`, `get_task`, `create_task`, `quick_add`, `update_task`, `delete_task`, `add_subtask`, `set_subtask`, `list_projects`, `create_project`, `rename_project`, `trash_project`, `completed_report`.

As mesmas ferramentas respondem por HTTP simples, em `POST /api/<ferramenta>` com os argumentos em JSON. `GET /api` lista todas com seus parâmetros.

```sh
curl http://127.0.0.1:47821/api/quick_add -d '{"text": "revisar proposta sexta 14h !alta"}'
```

O servidor escuta apenas em `127.0.0.1` e recusa requisições com `Origin` de outros sites.

## Dados

| Sistema | Pasta |
| --- | --- |
| Windows | `%APPDATA%\to-dolis` |
| Linux | `$XDG_DATA_HOME/to-dolis` ou `~/.local/share/to-dolis` |

- `tasks.json`: projetos e tarefas (a pasta deste arquivo pode ser trocada nas configurações)
- `config.json`: preferências e chaves de API

As chaves de API ficam apenas nesse arquivo local. A pasta pode ser aberta em **Configurações → Pasta de dados**.

## Desenvolvimento

```sh
cargo run       # modo debug
cargo test      # testes
```

`TODOLIS_SHOTS=pasta cargo test screens -- --ignored` desenha as telas em imagens `.ppm`, sem abrir janela.

| Caminho | Conteúdo |
| --- | --- |
| `src/main.rs` | Estado, ligação com a interface e callbacks |
| `src/data.rs` | Modelo de dados, árvore de tarefas e persistência |
| `src/quick.rs` | Adição rápida, repetições e linguagem dos filtros |
| `src/views.rs` | Campos do detalhe, ordenação, relatórios e blocos do calendário |
| `src/ics.rs` | Importação e exportação `.ics` |
| `src/autostart.rs` | Abrir junto com o sistema |
| `src/notify.rs` | Notificações do sistema |
| `src/map.rs` | Layout do mapa mental |
| `src/mcp.rs` | Servidor MCP (JSON-RPC sobre HTTP) e API REST |
| `src/chat.rs` | Integração com Anthropic, OpenRouter e Claude Code |
| `src/quota.rs` | Leitura de cota dos clientes de IA |
| `ui/app.slint` | Interface |
| `lang/*.json` | Textos da interface |

Para adicionar um idioma, copie `lang/en.json`, traduza os valores e mantenha as mesmas chaves (um teste verifica isso).

## Licença

[PolyForm Noncommercial 1.0.0](LICENSE). Uso pessoal, estudo, pesquisa e uso por organizações sem fins lucrativos são permitidos; uso comercial não é. Para uso comercial, entre em contato.

## Créditos

Fontes [JetBrains Mono](https://www.jetbrains.com/lp/mono/) e [Doto](https://fonts.google.com/specimen/Doto), ambas sob a SIL Open Font License (licenças em `ui/fonts`).
