{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro populate_alerts_table(days_back=1, disable_samples=false) %}
    {% if execute %}
        {% set alerts_v2_relation = gannet.get_gannet_relation('alerts_v2') %}

        {% set test_alerts = gannet_cli.populate_test_alerts(days_back=days_back, disable_samples=disable_samples) %}
        {% set model_alerts = gannet_cli.populate_model_alerts(days_back=days_back) %}
        {% set source_freshness_alerts = gannet_cli.populate_source_freshness_alerts(days_back=days_back) %}
        
        {% set all_alerts = test_alerts + model_alerts + source_freshness_alerts %}

        {% set unhandled_alerts = [] %}
        {% for alert in all_alerts %}
            {% do gannet_cli.handle_exceeding_limit_alert_data(alert) %}
            {% do unhandled_alerts.append(alert) %}
        {% endfor %}
        {% do gannet.insert_rows(alerts_v2_relation, unhandled_alerts, on_query_exceed=gannet_cli.handle_exceeding_limit_alert_data) %}
    {% endif %}
    {% do return('') %}
{% endmacro %}


{% macro handle_exceeding_limit_alert_data(alert_row) %}
    {% set row_max_size = gannet.get_config_var('query_max_size') %}
    {% set column_max_size = gannet.get_column_size() %}

    {% set alert_data = alert_row['data'] %}
    {% set alert_data_dict = fromjson(alert_data) %}
    {% set risky_fields = ['test_rows_sample', 'test_results_query'] %}
    {% for risky_field in risky_fields %}
        {% set field_length = tojson(alert_data_dict.get(risky_field, {})) | length %}
        {% set exceeding_row_size = field_length > (row_max_size / 3) %}
        {% set exceeding_column_size = column_max_size and field_length > (column_max_size / 3) %}
        {% if exceeding_row_size or exceeding_column_size %}
            {% do alert_data_dict.update({risky_field: none}) %}            
        {% endif %}
    {% endfor %}
    {% do alert_row.update({'data': tojson(alert_data_dict)}) %}
{% endmacro %}
