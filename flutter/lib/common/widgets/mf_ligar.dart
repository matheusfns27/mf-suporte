// MF Suporte (r16): "Ligar computador remotamente", no menu dos dispositivos do painel que estão desligados.
// Quem decide se dá para ligar, e qual computador da mesma rede manda o sinal, é o painel; aqui só o pedido e o
// acompanhamento.
import 'dart:async';

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../../common.dart';
import 'mf_tela_inicial.dart';

const _intervalo = Duration(seconds: 5);
const _maxConsultas = 60; // 5 minutos

enum _Etapa { enviando, aguardando, ligou, semResposta, semSinal, erro }

bool _aberta = false;

/// O pedido que ainda não terminou. Reabrir a janela espera por ele: a resposta é guardada pelo endereço, e o POST e
/// o GET usam o mesmo.
Future<void>? _emAndamento;

void _guardarAndamento(Future<void> pedido) {
  _emAndamento = pedido;
  pedido.whenComplete(() {
    if (identical(_emAndamento, pedido)) _emAndamento = null;
  });
}

/// Pede ao painel para ligar o computador e acompanha até ele ligar, até 5 minutos. Fechar a janela só para o
/// acompanhamento: o pedido continua no painel.
Future<void> mfLigarComputador(String id) async {
  if (_aberta || !mfNoPainel(id)) return;
  _aberta = true;
  final caminho = '/api/dispositivos/$id/ligar';
  final etapa = _Etapa.enviando.obs;
  final erro = ''.obs;
  Timer? relogio;
  var fechada = false;
  var ocupado = false;
  var consultas = 0;
  var sinalSaiu = false; // algum computador da rede confirmou o envio
  var respondeu = true; // a última consulta teve resposta do painel

  bool acabou() =>
      etapa.value != _Etapa.enviando && etapa.value != _Etapa.aguardando;

  void terminar(_Etapa fim) {
    relogio?.cancel();
    etapa.value = fim;
  }

  void falhar(String mensagem) {
    erro.value = mensagem;
    terminar(_Etapa.erro);
  }

  void naoLigou() =>
      terminar(sinalSaiu ? _Etapa.semResposta : _Etapa.semSinal);

  void ler(Map<String, dynamic> resposta) {
    final pedido = resposta['pedido'];
    final situacao = pedido is Map ? pedido['situacao'] : null;
    // Uma vez que saiu, não volta atrás.
    if (situacao == 'enviado' ||
        (pedido is Map && pedido['enviado_em'] != null)) {
      sinalSaiu = true;
    }
    if (situacao == 'ligou') {
      terminar(_Etapa.ligou);
    } else if (acabou()) {
      return; // resposta atrasada, depois do prazo
    } else if (situacao == 'enviado') {
      etapa.value = _Etapa.aguardando;
    } else if (situacao == 'sem_resposta') {
      naoLigou();
    }
  }

  Future<void> consultar() async {
    ocupado = true;
    respondeu = false;
    try {
      final resposta = await mfPedirAoPainel(caminho);
      // Sem o campo, a resposta não é do painel (proxy, bloqueio).
      respondeu = resposta.containsKey('pedido');
      if (!fechada) ler(resposta);
    } on MfFalhaPainel catch (e) {
      // Falha passageira: tenta na próxima. Sem a conta ou sem o computador no painel, não adianta.
      if (!fechada && (e.status == 401 || e.status == 404)) {
        falhar(e.mensagem);
      }
    } catch (e) {
      debugPrint('mf ligar: falha ao consultar');
    } finally {
      ocupado = false;
    }
  }

  Future<void> pedir(Future<void>? anterior) async {
    if (anterior != null) await anterior;
    if (fechada) return;
    try {
      final resposta = await mfPedirAoPainel(caminho, enviar: true);
      if (fechada) return;
      ler(resposta);
    } on MfFalhaPainel catch (e) {
      if (!fechada) falhar(e.mensagem);
    } catch (e) {
      debugPrint('mf ligar: falha ao pedir');
      if (!fechada) falhar(translate('mf-add-device-error-tip'));
    }
    if (fechada || acabou()) return;
    relogio = Timer.periodic(_intervalo, (_) {
      consultas++;
      if (consultas > _maxConsultas) {
        // Sem contato com o painel não dá para afirmar o que aconteceu.
        if (respondeu) {
          naoLigou();
        } else {
          falhar(translate('mf-add-device-error-tip'));
        }
      } else if (!ocupado) {
        _guardarAndamento(consultar());
      }
    });
  }

  var pediu = false;
  try {
    await gFFI.dialogManager.show<void>((setState, close, context) {
      // Só com a janela na tela: se ela não abrir, nenhum pedido sai.
      if (!pediu) {
        pediu = true;
        WidgetsBinding.instance.addPostFrameCallback(
            (_) => _guardarAndamento(pedir(_emAndamento)));
      }
      return CustomAlertDialog(
        title: Text(translate('mf-wake-device')),
        contentBoxConstraints:
            const BoxConstraints(minWidth: 360, maxWidth: 360),
        content: Obx(() => _conteudo(context, etapa.value, erro.value)),
        actions: [dialogButton('Close', onPressed: close)],
        onSubmit: close,
        onCancel: close,
      );
    }, clickMaskDismiss: true);
  } catch (e) {
    debugPrint('mf ligar: falha ao abrir a janela');
  } finally {
    fechada = true;
    relogio?.cancel();
    _aberta = false;
  }
}

Widget _conteudo(BuildContext context, _Etapa etapa, String erro) {
  final cores = Theme.of(context).colorScheme;
  final String texto;
  switch (etapa) {
    case _Etapa.enviando:
      texto = translate('mf-wake-sending');
      break;
    case _Etapa.aguardando:
      texto = translate('mf-wake-sent');
      break;
    case _Etapa.ligou:
      texto = translate('mf-wake-on');
      break;
    case _Etapa.semResposta:
      texto = translate('mf-wake-no-answer');
      break;
    case _Etapa.semSinal:
      texto = translate('mf-wake-not-sent');
      break;
    case _Etapa.erro:
      texto = erro;
      break;
  }
  return Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(texto,
          style: TextStyle(
              fontSize: 15, color: etapa == _Etapa.erro ? cores.error : null)),
      if (etapa == _Etapa.semResposta)
        Padding(
          padding: const EdgeInsets.only(top: 8),
          child: Text(translate('mf-wake-no-answer-tip'),
              style: const TextStyle(fontSize: 13)),
        ),
      if (etapa == _Etapa.enviando || etapa == _Etapa.aguardando)
        const Padding(
          padding: EdgeInsets.only(top: 16),
          child: LinearProgressIndicator(),
        ),
    ],
  );
}
