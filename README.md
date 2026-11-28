# MSIX Portátil 0.4.0

Utilitário nativo, em Rust, para examinar e extrair pacotes locais no Windows x64. O modo local não precisa do App Installer, PowerShell, Electron ou WebView. Não instala nem registra pacotes no Windows.

![Captura do layout compartilhado da tela inicial](docs/interface.svg)

*Render do mesmo layout compartilhado com o app, em um teste fora da tela. A moldura do Windows e os controles nativos podem variar; isto não é uma captura do aplicativo executado no Windows.*

## Novidades da 0.4

- Área de trabalho em preto e branco com navegação lateral. A janela se reorganiza ao redimensionar. A ação principal acompanha a etapa atual, sem mostrar botões que ainda não podem ser usados.
- Solte ou selecione até 32 pacotes de uma vez. A fila acompanha quais estão aguardando, prontos ou extraídos. Selecione um item para inspecioná-lo e extraia de forma explícita, um por vez. A fila é só da sessão; **Remover da fila** não apaga o pacote nem os arquivos extraídos.
- A área de inspeção separa o manifesto e os aplicativos. No fim aparecem os controles de abrir a pasta, criar atalho e abrir um aplicativo compatível. A Loja indica se o WinGet foi encontrado, mas isso por si só não garante que ele funcione.
- O botão **Movimento** altera e salva a preferência. O app também respeita as configurações de animação e alto contraste do Windows.

Atalhos: **Ctrl+O** arquivos, **Ctrl+L** Loja Microsoft, **Ctrl+M** movimento, **F1** guia.

## Loja Microsoft

![Prévia ilustrativa da janela Loja Microsoft](docs/loja.svg)

- **Link de produto ou Product ID:** o app usa o comando oficial de download do **WinGet**, sem aceitar acordos nem omitir licenças em seu nome. Siga os avisos na janela do WinGet. A Microsoft pode exigir conta Entra ID, permissão, licença ou região compatível. O produto precisa oferecer um pacote para download. O WinGet pode estar indisponível se o App Installer estiver quebrado.
- **Link HTTPS direto de um pacote Microsoft:** use um endereço de arquivo, não o de uma página. O downloader nativo não usa WinGet. Só aceita os domínios de download da Microsoft definidos no aplicativo, valida cada redirecionamento, usa o TLS do Windows sem exceções, verifica a estrutura do pacote e limita o arquivo a 4 GiB. Não trata páginas de terceiros como um endereço oficial e não baixa instaladores EXE/MSI.
- Escolha o item baixado e clique em **Usar no extrator** para voltar à inspeção. O download não instala, não abre aplicativo e não verifica sua assinatura. O arquivo recebe a marca de origem do Windows. A importação local continua disponível se o serviço da Microsoft não puder fornecer o pacote.

Não é um gerador de links da Store. O fluxo foi inspirado na referência compartilhada, mas o app não usa nem consulta o site de terceiros. [Documentação oficial do WinGet Download](https://learn.microsoft.com/en-us/windows/package-manager/winget/download).

## Primeiro uso

1. Extraia o ZIP completo no Explorador.
2. Abra **MSIX-Portatil.exe** como usuário normal.
3. Arraste ou selecione arquivos locais `.msix`, `.appx`, `.msixbundle` ou `.appxbundle` ou clique em **Selecionar pacote…** (atalho **Ctrl+O**).
4. Confira o pacote, a arquitetura e os aplicativos do manifesto. Clique em **Extrair em nova pasta**.
5. Nos aplicativos compatíveis, selecione um na lista e clique em **Abrir aplicativo…** ou **Criar atalho…**. Ambos pedem confirmação. Para apenas inspecionar os arquivos, use **Abrir pasta extraída**.

Também é possível arrastar um pacote para o próprio executável no Explorador: o aplicativo inicia a inspeção, sem extrair ou executar nada automaticamente. O app não muda as associações de arquivos.

As cópias extraídas ficam em `%LOCALAPPDATA%\MSIXPortatil\Pacotes`; **Meus arquivos** abre essa pasta. Cada extração cria uma pasta nova. O utilitário não atualiza, remove ou sobrescreve as cópias anteriores. Downloads bem-sucedidos ficam separados em `%LOCALAPPDATA%\MSIXPortatil\Downloads Microsoft`; nada é instalado automaticamente. Para descartar uma cópia, feche o app extraído, apague somente a pasta escolhida e o atalho associado, se tiver criado. Isso não limpa dados criados pelo app por conta própria.

## Compatibilidade e segurança

- ZIP para Windows x64 (Intel/AMD). Pacotes de aplicativo x64 têm prioridade; caso não existam, o utilitário procura neutro e x86 compatível. A arquitetura do executável também é conferida. Windows de 32 bits e ARM64 não estão contemplados nesta entrega.
- Funciona como **extrator e lançador**, não como reparador do Windows nem substituto completo do instalador. Apps UWP, apps isolados, apps com ativação especial, recursos de bundle, dependências, serviços, aliases e chaves de registro podem depender da instalação oficial. Pacotes de recursos do bundle são listados, não mesclados. Bundles que dependem de arquivos externos não são suportados.
- O modo local não acessa rede ou contas. A Loja só inicia uma conexão depois da sua confirmação; eventual autenticação de produto é feita na janela oficial do WinGet. Arquivos são gravados em um diretório privado do usuário, sem pedir privilégios administrativos para extrair. Nada é executado automaticamente; o lançamento confirmado é solicitado ao Shell do Windows. Aplicativos iniciados não ficam isolados.
- O nome do editor vem do manifesto e **não** prova identidade. O utilitário não verifica a assinatura do pacote. Use apenas arquivos de origem confiável. Arquivos extraídos recebem marca de origem de Internet; se o destino não oferecer suporte a essa marca, a extração é interrompida. Se a segurança do Windows bloquear algo, mantenha a proteção.
- Limites: entrada de 12 GiB, até 30.000 entradas, arquivo interno de 4 GiB, total extraído de 8 GiB, manifesto de 2 MiB. Um bundle também pode ocupar espaço temporário para seu pacote interno. Extração ou inspeção não comprovam que o aplicativo abre.

Referências do formato: [manifesto de aplicativos](https://learn.microsoft.com/en-us/uwp/schemas/appxpackage/uapmanifestschema/element-application) e [manifesto de bundles](https://learn.microsoft.com/en-us/uwp/schemas/bundlemanifestschema/element-package), Microsoft Learn.

## Código-fonte

Para recompilar no Windows x64 com Rust instalado (e linker da toolchain Windows): `cargo build --locked --release`. O executável é `target/release/msix-portatil.exe`. O ZIP já fornece o executável para uso, sem precisar instalar Rust. Execute os testes sintéticos do extrator com `cargo test --locked`.


## Publicar no GitHub

Use os **arquivos e pastas deste código-fonte** na raiz do repositório, incluindo `.github/`. Não envie `target/` nem inclua o ZIP do executável no histórico: anexe o ZIP Windows x64 a uma Release (por exemplo, `v0.4.0`). O workflow incluído roda os testes e disponibiliza um artefato de compilação; não cria uma Release automaticamente. Nenhuma licença para o projeto foi escolhida: se quiser que outras pessoas possam reutilizar, modificar e distribuir o código, escolha uma licença antes de anunciar como open source. As dependências mantêm suas próprias licenças.

## Validação

Testes do motor, regras de URL e redirecionamento, fila, layout e animação: pacotes, seleção de arquitetura, segurança de caminhos, duas extrações independentes, compatibilidade declarada e progresso por bytes/itens. O executável do ZIP foi compilado e inspecionado para Windows x64; a interface, o download real via WinHTTP/WinGet, os atalhos e a abertura de programas ainda precisam de teste em um Windows real. Para esse teste, use primeiro um pacote local confiável e confirme que o aplicativo só abre depois de clicar em **Abrir aplicativo…** e confirmar.

O exemplo `verify_workbench` executa o caminho entre fila, leitura de manifesto e extração real de um bundle sintético, sem abrir o executável extraído, e gera SVGs usando a cena e as medidas que a janela usa. A captura não verifica o teclado, cliques, fontes, diálogos ou integração de arquivos no Windows.

Os recursos de ícone e versão em `assets/app.res` e `assets/app.x64.o` são gerados do SVG/ICO, do manifesto e de `assets/app.rc`. Para regenerar com MinGW dentro de `assets/`:
```sh
x86_64-w64-mingw32-windres -i app.rc -O res -o app.res
x86_64-w64-mingw32-windres -i app.res -J res -O coff -o app.x64.o
```
