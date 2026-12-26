<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/nimbo.svg">
    <img src="assets/nimbo-mono.svg" width="140" alt="Nimbo">
  </picture>
</p>

<h1 align="center">Nimbo</h1>

Dock e barra de menus de vidro para **Windows 11**, em Rust nativo. Ocupa o lugar da
taskbar (ou flutua por cima dela), sem injeção, sem hooks e sem administrador.

- Apps fixas e abertas, com os ícones reais e ampliação ao passar o rato.
- Barra de menus como a do Mac: app da frente, música, processador, memória, horas.
- Control Center, com escolha da saída de som, e bateria dos AirPods.
- Calendário e tempo ([Open-Meteo](https://open-meteo.com), CC BY 4.0). É a única
  coisa que vai à internet; `weather = ""` desliga.
- Reciclagem na dock; roda do rato no altifalante para mudar o som.
- Explorador de ficheiros próprio, com abas e o menu normal do Windows.
- Vidro desfocado ao vivo, com a cor do teu papel de parede.
- Sai da frente em ecrã inteiro.

## Usar

```powershell
cargo build --release
.\target\release\nimbo-guard.exe
```

Para a instalar, com atalho no menu Iniciar e a abrir com o Windows:

```powershell
.\target\release\nimbo-guard.exe --install
```

Corre o mesmo comando para atualizar; a configuração mantém-se. `--uninstall`
desfaz tudo.

Menu do logótipo: configuração, mostrar a taskbar, reiniciar, sair.

## A taskbar volta sempre

O estado dela fica escrito antes de ser escondida. Se a Nimbo fechar ou crashar,
o guarda repõe-na. Em último caso: `nimbo-guard.exe --restore`.

## Licença

MIT. `crates/` contém código do [Smooth](https://github.com/fursonek/smooth),
usado sob a licença MIT (ver `crates/README.md`).
