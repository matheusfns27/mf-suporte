// MF Suporte (r14): peças próprias da tela inicial do computador.
// - MfContaRodape: Entrar/Sair no rodapé da coluna esquerda.
// - MfBotaoAdicionar e mfAdicionarDispositivo(): cadastro de um dispositivo no painel (ID, nome e grupo).
// Quem decide se a conta pode adicionar é o servidor; aqui o botão só some para quem não pode.
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/platform_model.dart';
import '../../models/user_model.dart';
import '../../utils/http_service.dart' as http;
import '../formatter/id_formatter.dart';
import 'login.dart';

/// A busca da lista está aberta: em janela estreita o botão mostra só o ícone, para não cobrir as abas.
final RxBool mfBuscaAberta = false.obs;

class MfContaRodape extends StatelessWidget {
  const MfContaRodape({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    if (bind.isDisableAccount()) return const SizedBox.shrink();
    return Obx(() {
      final logado = gFFI.userModel.userName.value.isNotEmpty;
      final nome = gFFI.userModel.displayNameOrUserName;
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const Divider(height: 1),
          const SizedBox(height: 10),
          if (logado)
            Tooltip(
              message: gFFI.userModel.accountLabelWithHandle,
              child: Row(
                children: [
                  const Icon(Icons.person_outline, size: 18),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(nome,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 13)),
                  ),
                ],
              ),
            ).marginOnly(bottom: 8, left: 2, right: 2),
          OutlinedButton.icon(
            onPressed: () => logado ? logOutConfirmDialog() : loginDialog(),
            icon: Icon(logado ? Icons.logout : Icons.login, size: 16),
            label: Text(translate(logado ? 'Logout' : 'mf-login-button'),
                maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
        ],
      ).marginOnly(left: 20, right: 16, bottom: 12, top: 4);
    });
  }
}

class MfBotaoAdicionar extends StatelessWidget {
  const MfBotaoAdicionar({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    if (bind.isDisableAccount()) return const SizedBox.shrink();
    final larguraJanela = MediaQuery.of(context).size.width;
    return Obx(() {
      // Deslogado, aparece para todos (abre o login). Logado, só para quem pode adicionar (master e admin).
      final some = gFFI.userModel.userName.value.isNotEmpty &&
          !gFFI.userModel.isAdmin.value;
      if (some) return const SizedBox.shrink();
      final soIcone =
          larguraJanela < 780 || (mfBuscaAberta.value && larguraJanela < 1000);
      final texto = translate('mf-add-device');
      final estilo = OutlinedButton.styleFrom(
        foregroundColor: MyTheme.accent,
        side: const BorderSide(color: MyTheme.accent),
        minimumSize: const Size(0, 28),
        padding: EdgeInsets.symmetric(horizontal: soIcone ? 6 : 10),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        visualDensity: VisualDensity.standard, // a compacta do Windows deixaria o botão com 20 px
      );
      final botao = soIcone
          ? OutlinedButton(
              style: estilo,
              onPressed: mfAdicionarDispositivo,
              child: const Icon(Icons.add, size: 16))
          : OutlinedButton.icon(
              style: estilo,
              onPressed: mfAdicionarDispositivo,
              icon: const Icon(Icons.add, size: 16),
              label: Text(texto, style: const TextStyle(fontSize: 12)));
      return Tooltip(message: texto, child: botao).marginOnly(left: 8);
    });
  }
}

class _Grupo {
  final int id; // 0 = sem grupo
  final String nome;
  _Grupo(this.id, this.nome);
}

class _FalhaPainel implements Exception {
  final String mensagem;
  _FalhaPainel(this.mensagem);
}

Future<Map<String, dynamic>> _pedir(String caminho, {Object? corpo}) async {
  final http.Response resp;
  try {
    final uri = Uri.parse('${await bind.mainGetApiServer()}$caminho');
    final cabecalhos = getHttpHeaders();
    cabecalhos['Content-Type'] = 'application/json';
    resp = corpo == null
        ? await http.get(uri, headers: cabecalhos)
        : await http.post(uri, headers: cabecalhos, body: jsonEncode(corpo));
  } catch (e) {
    debugPrint('mf dispositivos: sem resposta do painel');
    throw _FalhaPainel(translate('mf-add-device-error-tip'));
  }
  Map<String, dynamic> dados = {};
  try {
    dados = jsonDecode(decode_http_response(resp)) as Map<String, dynamic>;
  } catch (_) {
    // resposta que não é do painel (proxy, bloqueio): cai na mensagem genérica
  }
  if (resp.statusCode == 200 || resp.statusCode == 201) return dados;
  if (resp.statusCode == 401) await gFFI.userModel.reset(resetOther: true);
  final erro = dados['error'];
  throw _FalhaPainel(erro is String && erro.isNotEmpty
      ? erro
      : translate('mf-add-device-error-tip'));
}

bool _abrindo = false;

/// Abre o login se preciso, busca os grupos no painel e mostra a janela de cadastro.
Future<void> mfAdicionarDispositivo() async {
  if (_abrindo) return; // clique duplo não abre duas janelas
  _abrindo = true;
  try {
    // Pelo estado, não pelo retorno: com 2FA o loginDialog devolve false mesmo quando o login dá certo.
    if (!gFFI.userModel.isLogin) await loginDialog();
    if (!gFFI.userModel.isLogin) return;
    if (!gFFI.userModel.isAdmin.value) {
      showToast(translate('mf-add-device-denied-tip'));
      return;
    }
    var cancelado = false;
    final aviso = gFFI.dialogManager
        .showLoading(translate('Waiting'), onCancel: () => cancelado = true);
    final grupos = <_Grupo>[_Grupo(0, translate('mf-no-group'))];
    try {
      final r = await _pedir('/api/dispositivos/opcoes');
      for (final g in (r['grupos'] as List? ?? const [])) {
        grupos.add(_Grupo(g['id'] as int, g['nome'] as String));
      }
    } on _FalhaPainel catch (e) {
      if (!cancelado) showToast(e.mensagem);
      return;
    } finally {
      gFFI.dialogManager.dismissByTag(aviso);
    }
    if (cancelado) return;
    await _janela(grupos);
  } catch (e) {
    debugPrint('mf dispositivos: falha ao abrir a janela');
    showToast(translate('mf-add-device-error-tip'));
  } finally {
    _abrindo = false;
  }
}

Future<void> _janela(List<_Grupo> grupos) async {
  final id = IDTextEditingController(text: '');
  final nome = TextEditingController();
  final grupo = TextEditingController(text: grupos.first.nome);
  final enviando = false.obs;
  final erroId = ''.obs;
  final erroGrupo = ''.obs;
  final erro = ''.obs;

  await gFFI.dialogManager.show<bool>((setState, close, context) {
    enviar() async {
      if (enviando.value) return;
      erroId.value = '';
      erroGrupo.value = '';
      erro.value = '';
      final rid = id.id.trim();
      if (rid.isEmpty) {
        erroId.value = translate('mf-add-device-id-tip');
        return;
      }
      // O campo aceita digitar para buscar: só vale um grupo que exista na lista.
      final digitado = grupo.text.trim().toLowerCase();
      final escolhido =
          grupos.firstWhereOrNull((g) => g.nome.trim().toLowerCase() == digitado);
      if (escolhido == null) {
        erroGrupo.value = translate('mf-add-device-group-tip');
        return;
      }
      enviando.value = true;
      try {
        await _pedir('/api/dispositivos', corpo: {
          'rustdesk_id': rid,
          'nome': nome.text.trim(),
          'grupo_id': escolhido.id == 0 ? null : escolhido.id,
        });
        close(true);
        showToast(translate('mf-add-device-ok-tip'));
        await UserModel.updateOtherModels();
      } on _FalhaPainel catch (e) {
        erro.value = e.mensagem;
      } finally {
        enviando.value = false;
      }
    }

    cancelar() {
      if (!enviando.value) close();
    }

    Widget rotulo(String t) =>
        Text(t, style: const TextStyle(fontSize: 13)).marginOnly(bottom: 4);

    return CustomAlertDialog(
      title: Text(translate('mf-add-device')),
      contentBoxConstraints: const BoxConstraints(minWidth: 360, maxWidth: 360),
      content: Obx(() => Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              rotulo(translate('ID')),
              TextField(
                controller: id,
                autofocus: true,
                enabled: !enviando.value,
                inputFormatters: [
                  LengthLimitingTextInputFormatter(40),
                  IDTextInputFormatter(),
                ],
                decoration: InputDecoration(
                    errorText: erroId.value.isEmpty ? null : erroId.value,
                    errorMaxLines: 3),
              ).marginOnly(bottom: 12),
              rotulo(translate('Name')),
              TextField(
                controller: nome,
                enabled: !enviando.value,
                inputFormatters: [LengthLimitingTextInputFormatter(120)],
              ).marginOnly(bottom: 12),
              rotulo(translate('Group')),
              DropdownMenu<int>(
                width: 360,
                menuHeight: 240,
                enabled: !enviando.value,
                enableFilter: true,
                // Busca própria: a do Flutter 3.24.5 quebra o campo quando o filtro encurta a lista.
                searchCallback: (itens, texto) {
                  final t = texto.trim().toLowerCase();
                  if (t.isEmpty) return null;
                  var i = itens
                      .indexWhere((e) => e.label.trim().toLowerCase() == t);
                  if (i < 0) {
                    i = itens
                        .indexWhere((e) => e.label.toLowerCase().contains(t));
                  }
                  return i < 0 ? null : i;
                },
                requestFocusOnTap: true,
                controller: grupo,
                initialSelection: grupos.first.id,
                errorText: erroGrupo.value.isEmpty ? null : erroGrupo.value,
                dropdownMenuEntries: grupos
                    .map((g) => DropdownMenuEntry(value: g.id, label: g.nome))
                    .toList(),
              ),
              if (erro.value.isNotEmpty)
                Text(erro.value,
                        style: TextStyle(
                            fontSize: 13,
                            color: Theme.of(context).colorScheme.error))
                    .marginOnly(top: 12),
              if (enviando.value)
                const LinearProgressIndicator().marginOnly(top: 12),
            ],
          )),
      actions: [
        dialogButton('Cancel', onPressed: cancelar, isOutline: true),
        dialogButton('Add', onPressed: enviar),
      ],
      onSubmit: enviar,
      onCancel: cancelar,
    );
  });
}
