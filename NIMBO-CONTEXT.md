# Nimbo — documento de contexto (handoff)

Este ficheiro resume **tudo** o que é preciso para continuar o projeto Nimbo
num chat novo. Faz upload dele (e, se quiseres, do zip do projeto) no início
da próxima conversa.

---

## 1. O que é a Nimbo

Dock e barra de menus de vidro para **Windows 11**, em **Rust nativo**. Mistura a
engenharia e o visual do **Smooth** (github.com/fursonek/smooth) com ideias do
macOS. Antes chamava-se "Maré". Repo: https://github.com/rubenbap/nimbo

**Regra central:** nada de problemas com antivírus, jogos ou anti-cheats. A
Nimbo não injeta código, não usa hooks, não mexe em ficheiros do sistema e não
pede administrador. Por omissão esconde a taskbar do Windows e fica no lugar
dela; o processo de guarda repõe-na sempre. Com `taskbar = "manter"` flutua por
cima. Em ecrã inteiro (jogos) sai da frente e deixa de trabalhar.

**Licenças:** `crates/motion`, `shapes` e `compose` vêm do Smooth sob MIT. O
resto do Smooth é GPL-3.0: **não copiar** nada de `core`, `platform` ou `shell`.

## 2. Estado atual (v0.5, 26/12/2026)

A v0.1 usava egui: ficava atrás da taskbar e o vidro saía cinzento. A v0.2 foi
reescrita sobre o compositor do Windows (Windows.UI.Composition).

- **Em cima, barra de menus tal e qual a do Mac** (pedido do Ruben): a toda a
  largura, 28 px. Esquerda: logótipo (menu do sistema), app da frente, Janela.
  Direita: música, processador, memória, rede, volume, Control Center, data.
  Os menus são de vidro, desenhados pela Nimbo.
- **Em baixo, só a dock**, com a ampliação do macOS: os ícones vizinhos
  afastam-se. Tem fundo de vidro (`dock_background`; o Ruben tirou-o e pediu-o de volta). A conta é feita pelo compositor (`Bar::spread`).
- **Control Center** (ícone na barra de menus): Wi-Fi/rede, Bluetooth, volume,
  brilho por DDC/CI, música, captura, bloquear.
- **AirPods**: ao ligarem-se, janela com a bateria, lida do anúncio Bluetooth.
- **Explorador** (`nimbo-files.exe`, pedido do Ruben): app à parte ao estilo do
  Finder, mas com os botões de janela do Windows à direita e a procura à
  esquerda (pedido). Barra lateral, abas, caminho clicável, procura nas subpastas, ícones e
  lista. Com `replace_explorer`, quando o do Windows abre uma pasta (Win+E,
  outras apps), a Nimbo esconde-o logo (HSHELL_WINDOWCREATED), abre o dela no mesmo sítio e fecha-o, sem hooks
  (`platform::take_over`; diário em `%LOCALAPPDATA%\nimbo\explorador.txt`).
  Mudar o Win+E pelo registo (CLSID 52205fd8) já não resulta no Windows 11 atual.
  "Win+E direto", no menu, liberta o atalho com `DisabledHotkeys` e usa
  RegisterHotKey; exige nova sessão. O menu do botão direito, copiar, apagar e arrastar são os do Windows.
- **v0.4, por confirmar no PC do Ruben**: roda do rato sobre o altifalante (som)
  e sobre os reguladores; calendário próprio ao clicar na data ou no tempo, com
  um botão para as notificações do Windows; "Ouvir em" no Control Center, se
  houver mais de uma saída (`IPolicyConfig`, interface não documentada do
  Windows); reciclagem no fim da dock (`show_trash`, ícones 54/55 de
  `imageres.dll`); tempo do Open-Meteo (`weather`, "Porto" por omissão, "" desliga);
  o explorador, aberto pela dock sem outra janela, repõe as abas
  (`%LOCALAPPDATA%\nimbo\abas.txt`). Pelo Win+E não: o Windows pede uma pasta certa.
- **v0.5, por confirmar no PC do Ruben**:
  - *Pesquisa* (Alt+Espaço; se ocupado, Ctrl+Alt+Espaço; lupa na barra). O teclado
    vai para `App::keys`, uma janela de um píxel; desenha-se em `Bar::show_search`.
    Apps de `shell:AppsFolder`, ficheiros lidos na hora das pastas pessoais (sem
    índice, 4 s no máximo). Em jogo o atalho desliga-se.
  - *Arrastar na dock*: reordena, fixa e, para cima, tira. Fica em
    `%APPDATA%\nimbo\dock.toml`, que passa a mandar mais do que `apps`.
  - *Segundo plano*: o Windows não deixa ler a área de notificação sem injeção.
    Cruza-se `HKCU\Control Panel\NotifyIconSettings` com os nomes dos processos,
    de 15 em 15 s. O menu próprio de cada app não está acessível.
  - *Vários ecrãs*: `App::screens`, um `Bar` e duas janelas por ecrã; `other_screens`.
  - *Atualizações*: `src/update.rs` lê a última release de `update::REPO`. Publicar:
    três .exe soltos numa release `vX.Y.Z` (o GitHub calcula o SHA-256).
- **Botões do Mac nas janelas** (`mac_buttons`, desligados por omissão: o Ruben
  preferiu os do Windows, porque no Discord ficavam mal): desenhados por cima dos do
  Windows na janela da frente (`App::track`), com a cor lida da barra de título.
  Só onde a janela confirma que os botões são os do Windows (`caption_buttons`) e
  a cor é lisa; no Discord, por exemplo, ficam os dele.
  Escondem-se enquanto ela se mexe. Exceções em `mac_buttons_skip`.
- O botão Iniciar da dock tem o logótipo do Windows, recortado em tempo real do
  ícone 36 de `imageres.dll` (`icons::windows_mark`); se falhar, fica o N.
- Apps fixas + fixadas na taskbar + abertas, com ícones reais e indicador.
- Clique: abre, traz para a frente ou minimiza. Meio: nova janela. Direito: menu.

### Por fazer
1. Explorador: vista em colunas, pré-visualização com a barra de espaço, editar
   os favoritos.
3. Pré-visualização de janelas (`compose/thumbs.rs` já o permite).
4. Logótipos dos sites do Firefox.
5. Largar ficheiros sobre as apps da dock.

## 3. Estrutura

```
crates/          -> código MIT do Smooth, sem alterações
src/main.rs      -> arranque
src/window.rs    -> janelas, eventos, menu, reserva de espaço no ecrã
src/bar.rs       -> tudo o que se vê
src/platform.rs  -> perguntas ao Windows: janelas, ícones, música, carga
src/quick.rs     -> rede, Bluetooth, som, brilho, deteção dos AirPods
src/dates.rs     -> contas do calendário (com testes)
src/weather.rs   -> o tempo, do Open-Meteo
src/find.rs      -> a pesquisa: pontuação, contas, pastas (com testes)
src/update.rs    -> atualizações pelo GitHub (com testes)
src/pods.rs      -> decifrar a bateria dos AirPods (com testes)
src/taskbar.rs   -> esconder e repor a taskbar (usado também pelo guarda)
src/startup.rs   -> instalar, atalho, abrir com o Windows
src/model.rs     -> que janelas pertencem a que app (com testes)
src/icons.rs     -> tratamento das imagens (com testes)
src/config.rs    -> nimbo.toml
src/bin/guard.rs -> guarda
src/files/       -> o Explorador: app.rs (janela), shell.rs (Windows), list.rs
                    field.rs e tabs.rs (lógica, com testes)
```

## 4. Compilar e correr

```powershell
cargo build --release
.\target\release\nimbo-guard.exe
```

Instalar ou atualizar: `nimbo-guard.exe --install` (copia para
`%LOCALAPPDATA%\Programs\Nimbo`, atalho no Iniciar, abre com o Windows).

Se a taskbar alguma vez não voltar: `nimbo-guard.exe --restore`. Se a barra não
abrir, o motivo fica em `%LOCALAPPDATA%\nimbo\erro.txt`.

## 5. Notas

- **Anti-cheats** (regra do Ruben: nada que possa dar incompatibilidade): sem
  injeção, hooks, leitura de memória, teclas simuladas nem administrador. De um
  programa só se pede o nome (`PROCESS_QUERY_LIMITED_INFORMATION`), uma vez por
  janela; a lista de processos só traz nomes. Com um jogo em ecrã inteiro
  (`platform::AWAY`) não se faz nem isso, e a Nimbo esconde-se nesse ecrã.
- **Gastar o mínimo** (exigência do Ruben): nada de perguntar ao Windows de
  tempos a tempos o que ele avisa sozinho. Música, volume e janelas chegam por
  avisos; só o relógio (1 s) e o processador/memória (2 s) são periódicos. Em
  ecrã inteiro para quase tudo. `ferramentas/medir.ps1` mede CPU e memória.

- O Wine não tem o compositor: a parte visual só se testa em Windows a sério.
- Em Linux, `cargo test` corre a lógica (config, modelo, ícones).
- Fechar a barra antes de compilar, senão o .exe está em uso.

---

## 6. Como retomar no próximo chat

Começa com algo como:

> "Continuação do projeto Nimbo (dock de vidro para Windows 11 em Rust).
> Anexo o NIMBO-CONTEXT.md e o zip do projeto. O repo é
> github.com/rubenbap/nimbo. Quero avançar com [arranque automático /
> Control Center]."

Se anexares o zip, extrai-se e continua-se diretamente. Se preferires, o
código também está sempre atualizado no GitHub.

---

## 7. Logótipo

Um **N inclinado em duas peças**: uma dobrada (haste e diagonal) e uma
haste solta, separadas por um corte. **Sempre branco e sem fundo** (pedido). Segue o estilo de uma referência
que o Ruben mandou, com desenho próprio. `assets/nimbo-mono.svg` é
a versão escura, só para o README se ler no tema claro do GitHub.

Já rejeitados: cristal "Ametista", nuvem com N, fita com sombras, N direito
com corte na diagonal.
