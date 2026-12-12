{# The warehouse's own address, for the anonymous usage statistics: only its hash leaves this computer.
   Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro adapter_unique_id() %}
    {% do return(adapter.dispatch("get_adapter_unique_id", "gannet_cli")()) %}
{% endmacro %}

{% macro default__get_adapter_unique_id() %}
    {{ return(target.host) }}
{% endmacro %}

{% macro snowflake__get_adapter_unique_id() %}
    {{ return(target.account) }}
{% endmacro %}

{% macro bigquery__get_adapter_unique_id() %}
    {{ return(target.project) }}
{% endmacro %}

{% macro athena__get_adapter_unique_id() %}
    {{ return(target.s3_staging_dir) }}
{% endmacro %}

{% macro duckdb__get_adapter_unique_id() %}
    {{ return(target.path) }}
{% endmacro %}
