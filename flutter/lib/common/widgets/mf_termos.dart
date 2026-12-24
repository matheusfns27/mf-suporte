// MF Suporte (r15): aceite dos Termos de Uso, na instalação e ao abrir. A regra de quando pedir fica em
// src/mf_termos.rs; aqui só a tela.
import 'dart:async';
import 'dart:convert';
import 'dart:io' show exit;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:url_launcher/url_launcher_string.dart';
import 'package:window_manager/window_manager.dart';

const kMfUrlTermos = 'https://mfsolution.tech/suporte/termos.html';
const kMfUrlPrivacidade = 'https://mfsolution.tech/privacidade.html';

/// "abertura" (aberto sem instalar), "existente" (já instalado) ou vazio: nada a pedir.
Future<String> mfTermosPendente() async =>
    isWindows ? await bind.mainGetCommon(key: 'mf-termos-pendente') : '';

Future<bool> mfAceitarTermos(
    {required bool instalacao, required String identificacao}) async {
  if (!isWindows) return true;
  final pedido = jsonEncode(
      {'instalacao': instalacao, 'identificacao': identificacao.trim()});
  return await bind.mainGetCommon(key: 'mf-termos-aceitar:$pedido') == 'true';
}

/// Aviso, caixa "Li e aceito" (desmarcada) com os dois links e o campo opcional de nome ou empresa.
class MfTermosAceite extends StatefulWidget {
  final bool aceito;
  final bool habilitado;
  final ValueChanged<bool> aoMudar;
  final TextEditingController identificacao;

  const MfTermosAceite(
      {Key? key,
      required this.aceito,
      required this.aoMudar,
      required this.identificacao,
      this.habilitado = true})
      : super(key: key);

  @override
  State<MfTermosAceite> createState() => _MfTermosAceiteState();
}

class _MfTermosAceiteState extends State<MfTermosAceite> {
  late final _termos = TapGestureRecognizer()
    ..onTap = () => launchUrlString(kMfUrlTermos);
  late final _privacidade = TapGestureRecognizer()
    ..onTap = () => launchUrlString(kMfUrlPrivacidade);

  @override
  void dispose() {
    _termos.dispose();
    _privacidade.dispose();
    super.dispose();
  }

  void _trocar() {
    if (widget.habilitado) widget.aoMudar(!widget.aceito);
  }

  @override
  Widget build(BuildContext context) {
    final link = TextStyle(
        color: Theme.of(context).colorScheme.primary,
        decoration: TextDecoration.underline);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(translate('mf-terms-intro-tip')),
        const SizedBox(height: 12),
        InkWell(
          borderRadius: BorderRadius.circular(6),
          onTap: widget.habilitado ? _trocar : null,
          child: Row(children: [
            Checkbox(
              value: widget.aceito,
              onChanged: widget.habilitado ? (_) => _trocar() : null,
            ),
            const SizedBox(width: 4),
            Expanded(
              child: Text.rich(TextSpan(children: [
                TextSpan(text: translate('mf-terms-accept-1')),
                TextSpan(
                    text: translate('mf-terms-link'),
                    style: link,
                    recognizer: _termos),
                TextSpan(text: translate('mf-terms-accept-2')),
                TextSpan(
                    text: translate('mf-privacy-link'),
                    style: link,
                    recognizer: _privacidade),
                const TextSpan(text: '.'),
              ])),
            ),
          ]),
        ),
        const SizedBox(height: 12),
        TextField(
          controller: widget.identificacao,
          enabled: widget.habilitado,
          inputFormatters: [LengthLimitingTextInputFormatter(120)],
          decoration: InputDecoration(
            labelText: translate('mf-terms-name-label'),
            helperText: translate('mf-terms-name-tip'),
            helperMaxLines: 2,
            isDense: true,
            border: const OutlineInputBorder(),
          ),
        ).workaroundFreezeLinuxMint(),
      ],
    );
  }
}

/// Tela inteira, antes da janela principal. Enquanto ela está aberta, o programa sem instalar não fala com ninguém.
class MfTermosPagina extends StatefulWidget {
  final bool instalado;
  final Future<bool> Function(String identificacao) aoAceitar;
  final VoidCallback aoRecusar;

  const MfTermosPagina(
      {Key? key,
      required this.instalado,
      required this.aoAceitar,
      required this.aoRecusar})
      : super(key: key);

  @override
  State<MfTermosPagina> createState() => _MfTermosPaginaState();
}

class _MfTermosPaginaState extends State<MfTermosPagina>
    with WindowListener {
  final _identificacao = TextEditingController();
  bool _aceito = false;
  bool _gravando = false;
  bool _falhou = false;

  @override
  void initState() {
    super.initState();
    windowManager.addListener(this);
  }

  /// Fechar a janela (Alt+F4, barra de tarefas) vale como "Não aceito".
  @override
  void onWindowClose() {
    if (!_gravando) widget.aoRecusar();
  }

  @override
  void dispose() {
    windowManager.removeListener(this);
    _identificacao.dispose();
    super.dispose();
  }

  Future<void> _aceitar() async {
    setState(() {
      _gravando = true;
      _falhou = false;
    });
    var ok = false;
    try {
      ok = await widget.aoAceitar(_identificacao.text);
    } catch (e) {
      debugPrint('aceite dos termos: $e');
    }
    if (!mounted || ok) return;
    setState(() {
      _gravando = false;
      _falhou = true;
    });
  }

  @override
  Widget build(BuildContext context) {
    final tema = Theme.of(context);
    return Scaffold(
      backgroundColor: tema.colorScheme.background,
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          DragToMoveArea(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(32, 28, 32, 12),
              child: Text(translate('mf-terms-title'),
                  style: tema.textTheme.headlineSmall),
            ),
          ),
          Expanded(
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(32, 4, 32, 12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  MfTermosAceite(
                    aceito: _aceito,
                    habilitado: !_gravando,
                    identificacao: _identificacao,
                    aoMudar: (v) => setState(() => _aceito = v),
                  ),
                  if (widget.instalado)
                    Padding(
                      padding: const EdgeInsets.only(top: 16),
                      child: Text(translate('mf-terms-installed-tip')),
                    ),
                  if (_falhou)
                    Padding(
                      padding: const EdgeInsets.only(top: 16),
                      child: Text(translate('mf-terms-error-tip'),
                          style: TextStyle(color: tema.colorScheme.error)),
                    ),
                ],
              ),
            ),
          ),
          const Divider(height: 1),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 16),
            child: Wrap(
              alignment: WrapAlignment.end,
              spacing: 12,
              runSpacing: 8,
              children: [
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                      minimumSize: const Size(0, 44)),
                  onPressed: _gravando ? null : widget.aoRecusar,
                  child: Text(translate('mf-terms-refuse')),
                ),
                ElevatedButton(
                  style: ElevatedButton.styleFrom(
                      minimumSize: const Size(0, 44)),
                  onPressed: _aceito && !_gravando ? _aceitar : null,
                  child: Text(translate('mf-terms-accept')),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Mostra a tela e só volta depois do aceite. "Não aceito" encerra o programa (com ele instalado, o serviço segue).
Future<void> mfPedirAceite(
    {required bool instalado, required WindowOptions opcoes}) async {
  final fim = Completer<void>();
  // MaterialApp próprio, sem a `globalKey`: com ela, a janela principal herdaria esta tela.
  runApp(MaterialApp(
    debugShowCheckedModeBanner: false,
    theme: MyTheme.lightTheme,
    darkTheme: MyTheme.darkTheme,
    themeMode: MyTheme.currentThemeMode(),
    localizationsDelegates: const [
      GlobalMaterialLocalizations.delegate,
      GlobalWidgetsLocalizations.delegate,
      GlobalCupertinoLocalizations.delegate,
    ],
    supportedLocales: supportedLocales,
    home: MfTermosPagina(
      instalado: instalado,
      aoAceitar: (identificacao) async {
        final ok = await mfAceitarTermos(
            instalacao: false, identificacao: identificacao);
        if (ok && !fim.isCompleted) fim.complete();
        return ok;
      },
      aoRecusar: () => exit(0),
    ),
  ));
  final tamanho = await windowManager.getSize();
  await windowManager.waitUntilReadyToShow(opcoes, () async {
    await windowManager.show();
    await windowManager.focus();
    await windowManager.setOpacity(1);
  });
  await fim.future;
  await windowManager.hide();
  await windowManager.setSize(tamanho);
}
