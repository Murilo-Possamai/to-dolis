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
- Visões Hoje, Próximos, Calendário e Filtros, com filtros por status e ordenação
- Busca global (`Ctrl+K`) e criação rápida (`Ctrl+N`)
- Projetos recentes, renomear, duplicar e lixeira

**Mapa mental**
- Cada projeto pode ser visto como lista ou como mapa; os dois mostram os mesmos dados
- Arrastar um card para cima de outro muda o pai da tarefa
- Recolher ramos, posicionar cards livremente, zoom e navegação pelo teclado

**Assistente**
- Chat lateral com Anthropic API, OpenRouter ou Claude Code (usa a assinatura, sem chave de API)
- O assistente só altera tarefas através do servidor MCP do próprio app e não executa comandos no sistema
- Indicador de cota de uso para Claude Code, Codex e outros clientes detectados na máquina

**Integração**
- Servidor MCP embutido em `http://127.0.0.1:47821/mcp`, disponível enquanto o app estiver aberto
- Permite que Claude Code, Cursor, VS Code e Claude Desktop leiam e editem suas tarefas

**Interface**
- Tema escuro e claro, cor de destaque configurável e escala da interface
- Barra de título própria, bandeja do sistema e instância única
- Português e inglês

## Instalação

Ainda não há binários publicados. Para compilar é preciso o [Rust](https://rustup.rs) (edição 2024).

```sh
git clone https://github.com/Murilo-Possamai/to-dolis.git
cd to-dolis
cargo build --release
```

O executável fica em `target/release/to-dolis` (`to-dolis.exe` no Windows).

No Linux, o renderizador Skia e o Slint precisam de algumas bibliotecas de sistema. Em Debian/Ubuntu:

```sh
sudo apt install build-essential clang libfontconfig1-dev libxkbcommon-dev libwayland-dev
```

## Atalhos

| Atalho | Ação |
| --- | --- |
| `Ctrl+K` | Buscar |
| `Ctrl+N` | Nova tarefa |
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

Ferramentas expostas: `list_tasks`, `get_task`, `create_task`, `update_task`, `delete_task`, `add_subtask`, `set_subtask`, `list_projects`, `create_project`, `rename_project`, `trash_project`.

O servidor escuta apenas em `127.0.0.1` e recusa requisições com `Origin` de outros sites.

## Dados

| Sistema | Pasta |
| --- | --- |
| Windows | `%APPDATA%\to-dolis` |
| Linux | `$XDG_DATA_HOME/to-dolis` ou `~/.local/share/to-dolis` |

- `tasks.json`: projetos e tarefas
- `config.json`: preferências e chaves de API

As chaves de API ficam apenas nesse arquivo local. A pasta pode ser aberta em **Configurações → Pasta de dados**.

## Desenvolvimento

```sh
cargo run       # modo debug
cargo test      # testes
```

| Caminho | Conteúdo |
| --- | --- |
| `src/main.rs` | Estado, ligação com a interface e callbacks |
| `src/data.rs` | Modelo de dados, árvore de tarefas e persistência |
| `src/map.rs` | Layout do mapa mental |
| `src/mcp.rs` | Servidor MCP (JSON-RPC sobre HTTP) |
| `src/chat.rs` | Integração com Anthropic, OpenRouter e Claude Code |
| `src/quota.rs` | Leitura de cota dos clientes de IA |
| `ui/app.slint` | Interface |
| `lang/*.json` | Textos da interface |

Para adicionar um idioma, copie `lang/en.json`, traduza os valores e mantenha as mesmas chaves (um teste verifica isso).

## Licença

[PolyForm Noncommercial 1.0.0](LICENSE). Uso pessoal, estudo, pesquisa e uso por organizações sem fins lucrativos são permitidos; uso comercial não é. Para uso comercial, entre em contato.

## Créditos

Fontes [JetBrains Mono](https://www.jetbrains.com/lp/mono/) e [Doto](https://fonts.google.com/specimen/Doto), ambas sob a SIL Open Font License (licenças em `ui/fonts`).
