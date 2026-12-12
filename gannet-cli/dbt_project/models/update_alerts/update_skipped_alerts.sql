{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{{
  config(
    materialized = 'nothing',
    )
}}

-- depends_on: {{ ref('alerts_v2') }}

{% do gannet_cli.update_skipped_alerts(var("alert_ids")) %}
{{ gannet.no_results_query() }}
